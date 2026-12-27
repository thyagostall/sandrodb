use crate::error::{Error, Result};
use crate::node::{PAGE_SIZE, Page};
use crate::pager::{PageId, Pager};

const NEXT_WORD: usize = 0;
const FIRST_ITEM_WORD: usize = 1;
const ITEM_WORDS: usize = 2;
pub const CAPACITY: u64 = ((PAGE_SIZE / 8 - FIRST_ITEM_WORD) / ITEM_WORDS) as u64;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct FreeList {
    head_page: PageId,
    head_seq: u64,
    tail_page: PageId,
    tail_seq: u64,

    max_seq: u64,
    max_reusable_version: u64,
    commit_version: u64,
}

#[derive(Clone, Copy)]
struct Popped {
    id: PageId,
    old_head: Option<PageId>,
}

impl FreeList {
    pub fn create(pager: &mut impl Pager) -> Result<FreeList> {
        let first_page = new_list_page(pager)?;

        Ok(FreeList {
            head_page: first_page,
            head_seq: 0,
            tail_page: first_page,
            tail_seq: 0,
            max_seq: 0,
            max_reusable_version: 0,
            commit_version: 0,
        })
    }

    pub fn from_disk(fields: [u64; 4], page_count: u64) -> Option<FreeList> {
        let [head_page, head_seq, tail_page, tail_seq] = fields;
        let head_page = PageId::from_disk(head_page, page_count)?;
        let tail_page = PageId::from_disk(tail_page, page_count)?;

        (head_seq <= tail_seq).then_some(FreeList {
            head_page,
            head_seq,
            tail_page,
            tail_seq,
            max_seq: tail_seq,
            max_reusable_version: 0,
            commit_version: 0,
        })
    }

    pub fn to_disk(&self) -> [u64; 4] {
        [
            self.head_page.raw(),
            self.head_seq,
            self.tail_page.raw(),
            self.tail_seq,
        ]
    }

    pub fn pop(&mut self, pager: &mut impl Pager) -> Result<Option<PageId>> {
        let Some(popped) = self.pop_head(pager)? else {
            return Ok(None);
        };

        if let Some(old_head) = popped.old_head {
            self.push(pager, old_head)?;
        }

        Ok(Some(popped.id))
    }

    pub fn push(&mut self, pager: &mut impl Pager, id: PageId) -> Result<()> {
        write_item(
            pager.get_mut(self.tail_page)?,
            seq_to_slot(self.tail_seq),
            id,
            self.commit_version,
        );
        self.tail_seq += 1;

        if seq_to_slot(self.tail_seq) != 0 {
            return Ok(());
        }

        let popped = self.pop_head(pager)?;
        let next = match popped {
            Some(Popped { id, .. }) => id,
            None => new_list_page(pager)?,
        };

        write_next(pager.get_mut(self.tail_page)?, next);
        self.tail_page = next;

        if let Some(old_head) = popped.and_then(|popped| popped.old_head) {
            write_item(
                pager.get_mut(self.tail_page)?,
                0,
                old_head,
                self.commit_version,
            );
            self.tail_seq += 1;
        }

        Ok(())
    }

    pub fn set_max_seq(&mut self) {
        self.max_seq = self.tail_seq;
    }

    pub fn set_max_reusable_version(&mut self, version: u64) {
        self.max_reusable_version = version;
    }

    pub fn set_commit_version(&mut self, version: u64) {
        self.commit_version = version;
    }

    fn pop_head(&mut self, pager: &impl Pager) -> Result<Option<Popped>> {
        if self.head_seq == self.max_seq {
            return Ok(None);
        }

        let list_page = pager.get(self.head_page)?;
        let (id, freed_version) = read_item(list_page, seq_to_slot(self.head_seq))?;

        if freed_version > self.max_reusable_version {
            return Ok(None);
        }

        let next = read_next(list_page);
        let mut old_head = None;

        if seq_to_slot(self.head_seq + 1) == 0 {
            old_head = Some(self.head_page);
            self.head_page = next?;
        }

        self.head_seq += 1;
        Ok(Some(Popped { id, old_head }))
    }
}

fn new_list_page(pager: &mut impl Pager) -> Result<PageId> {
    pager.store(&[0; PAGE_SIZE])
}

fn seq_to_slot(seq: u64) -> usize {
    (seq % CAPACITY) as usize
}

fn read_next(list_page: &Page) -> Result<PageId> {
    PageId::from_raw(read_word(list_page, NEXT_WORD)).ok_or(Error::Corrupt)
}

fn write_next(list_page: &mut Page, next: PageId) {
    write_word(list_page, NEXT_WORD, next.raw());
}

fn read_item(list_page: &Page, slot: usize) -> Result<(PageId, u64)> {
    let first_word = FIRST_ITEM_WORD + slot * ITEM_WORDS;
    let id = PageId::from_raw(read_word(list_page, first_word)).ok_or(Error::Corrupt)?;

    Ok((id, read_word(list_page, first_word + 1)))
}

fn write_item(list_page: &mut Page, slot: usize, id: PageId, freed_version: u64) {
    let first_word = FIRST_ITEM_WORD + slot * ITEM_WORDS;

    write_word(list_page, first_word, id.raw());
    write_word(list_page, first_word + 1, freed_version);
}

fn read_word(page: &Page, index: usize) -> u64 {
    u64::from_le_bytes(page.as_chunks().0[index])
}

fn write_word(page: &mut Page, index: usize, value: u64) {
    page.as_chunks_mut().0[index] = value.to_le_bytes();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::memory::MemoryPager;

    const FIRST_ITEM: u64 = 1000;

    #[test]
    fn pop_should_fail_on_zero_item() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        list.push(&mut memory, PageId::new(10)).unwrap();
        list.set_max_seq();
        write_word(memory.get_mut(list.head_page).unwrap(), FIRST_ITEM_WORD, 0);

        assert!(matches!(list.pop(&mut memory), Err(Error::Corrupt)));
    }

    #[test]
    fn pop_should_return_none_when_empty() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();

        assert_eq!(list.pop(&mut memory).unwrap(), None);
    }

    #[test]
    fn pop_should_return_none_for_items_pushed_after_max_seq() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        list.push(&mut memory, PageId::new(10)).unwrap();
        list.set_max_seq();
        list.push(&mut memory, PageId::new(20)).unwrap();
        list.pop(&mut memory).unwrap();

        assert_eq!(list.pop(&mut memory).unwrap(), None);
    }

    #[test]
    fn pop_should_return_items_after_max_seq_advances() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        list.push(&mut memory, PageId::new(10)).unwrap();
        list.set_max_seq();
        list.push(&mut memory, PageId::new(20)).unwrap();
        list.pop(&mut memory).unwrap();

        list.set_max_seq();

        assert_eq!(list.pop(&mut memory).unwrap(), Some(PageId::new(20)));
    }

    #[test]
    fn pop_should_return_items_in_push_order() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        list.push(&mut memory, PageId::new(10)).unwrap();
        list.push(&mut memory, PageId::new(20)).unwrap();
        list.push(&mut memory, PageId::new(30)).unwrap();
        list.set_max_seq();

        assert_eq!(list.pop(&mut memory).unwrap(), Some(PageId::new(10)));
        assert_eq!(list.pop(&mut memory).unwrap(), Some(PageId::new(20)));
        assert_eq!(list.pop(&mut memory).unwrap(), Some(PageId::new(30)));
    }

    #[test]
    fn pop_should_return_items_in_order_across_pages() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        push_items(&mut list, &mut memory, CAPACITY + 1);
        list.set_max_seq();

        for i in 0..CAPACITY + 1 {
            assert_eq!(
                list.pop(&mut memory).unwrap(),
                Some(PageId::new(FIRST_ITEM + i))
            );
        }
    }

    #[test]
    fn pop_should_recycle_emptied_head_page() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let first_list_page = list.head_page;
        push_items(&mut list, &mut memory, CAPACITY);
        list.set_max_seq();

        pop_items(&mut list, &mut memory, CAPACITY);

        list.set_max_seq();
        assert_ne!(list.head_page, first_list_page);
        assert_eq!(list.pop(&mut memory).unwrap(), Some(first_list_page));
    }

    #[test]
    fn pop_should_return_none_for_page_freed_after_max_reusable_version() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        list.set_commit_version(5);
        list.push(&mut memory, PageId::new(10)).unwrap();
        list.set_max_seq();

        list.set_max_reusable_version(4);

        assert_eq!(list.pop(&mut memory).unwrap(), None);
    }

    #[test]
    fn pop_should_return_page_freed_at_max_reusable_version() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        list.set_commit_version(5);
        list.push(&mut memory, PageId::new(10)).unwrap();
        list.set_max_seq();

        list.set_max_reusable_version(5);

        assert_eq!(list.pop(&mut memory).unwrap(), Some(PageId::new(10)));
    }

    #[test]
    fn push_should_add_tail_page_when_full() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let first_list_page = list.tail_page;

        push_items(&mut list, &mut memory, CAPACITY);

        assert_ne!(list.tail_page, first_list_page);
        assert_eq!(memory.count_live_pages(), 2);
    }

    #[test]
    fn push_should_take_new_tail_page_from_list() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let free_page = fill_and_drain_first_page(&mut list, &mut memory);

        push_items(&mut list, &mut memory, CAPACITY);

        assert_eq!(list.tail_page, free_page);
    }

    #[test]
    fn push_should_recycle_head_page_it_empties() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let first_list_page = list.head_page;
        fill_and_drain_first_page(&mut list, &mut memory);

        push_items(&mut list, &mut memory, CAPACITY);

        list.set_max_seq();
        pop_items(&mut list, &mut memory, CAPACITY);
        assert_eq!(list.pop(&mut memory).unwrap(), Some(first_list_page));
    }

    fn push_items(list: &mut FreeList, memory: &mut MemoryPager, count: u64) {
        for i in 0..count {
            list.push(memory, PageId::new(FIRST_ITEM + i)).unwrap();
        }
    }

    fn pop_items(list: &mut FreeList, memory: &mut MemoryPager, count: u64) {
        for _ in 0..count {
            list.pop(memory).unwrap();
        }
    }

    fn fill_and_drain_first_page(list: &mut FreeList, memory: &mut MemoryPager) -> PageId {
        let free_page = memory.store(&[0; PAGE_SIZE]).unwrap();

        push_items(list, memory, CAPACITY - 1);
        list.push(memory, free_page).unwrap();
        list.set_max_seq();
        pop_items(list, memory, CAPACITY - 1);

        free_page
    }
}
