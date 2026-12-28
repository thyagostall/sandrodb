use std::collections::BTreeMap;
use std::iter::Peekable;
use std::ops::Bound;

use crate::btree::{BTree, BTreeCursor, Comparison};
use crate::error::Result;
use crate::pager::file::SnapshotPager;

type PendingEntries<'a> = Box<dyn Iterator<Item = (&'a Vec<u8>, &'a Option<Vec<u8>>)> + 'a>;

pub struct CombinedCursor<'a> {
    snapshot_cursor: BTreeCursor<'a, SnapshotPager>,
    pending_entries: Peekable<PendingEntries<'a>>,
    step: Step,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Next,
    Prev,
}

impl<'a> CombinedCursor<'a> {
    pub fn seek(
        snapshot_root: &BTree,
        pager: &'a SnapshotPager,
        pending_writes: &'a BTreeMap<Vec<u8>, Option<Vec<u8>>>,
        key: &[u8],
        comparison: Comparison,
    ) -> Result<CombinedCursor<'a>> {
        let (step, start) = match comparison {
            Comparison::GreaterEqual => (Step::Next, Bound::Included(key)),
            Comparison::Greater => (Step::Next, Bound::Excluded(key)),
            Comparison::LessEqual => (Step::Prev, Bound::Included(key)),
            Comparison::Less => (Step::Prev, Bound::Excluded(key)),
        };

        let pending_entries: PendingEntries<'a> = match step {
            Step::Next => Box::new(pending_writes.range::<[u8], _>((start, Bound::Unbounded))),
            Step::Prev => Box::new(
                pending_writes
                    .range::<[u8], _>((Bound::Unbounded, start))
                    .rev(),
            ),
        };

        Ok(CombinedCursor {
            snapshot_cursor: snapshot_root.seek(pager, key, comparison)?,
            pending_entries: pending_entries.peekable(),
            step,
        })
    }

    fn advance_snapshot(&mut self) -> Result<()> {
        match self.step {
            Step::Next => self.snapshot_cursor.move_next(),
            Step::Prev => self.snapshot_cursor.move_prev(),
        }
    }

    fn is_before(&self, left: &[u8], right: &[u8]) -> bool {
        match self.step {
            Step::Next => left < right,
            Step::Prev => left > right,
        }
    }
}

impl<'a> Iterator for CombinedCursor<'a> {
    type Item = Result<(&'a [u8], &'a [u8])>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let snapshot_entry = self.snapshot_cursor.current();

            let pending_entry = self
                .pending_entries
                .peek()
                .map(|&(pending_key, pending_val)| (pending_key.as_slice(), pending_val));

            let Some((pending_key, pending_val)) = pending_entry else {
                let entry = snapshot_entry?;

                return Some(self.advance_snapshot().map(|()| entry));
            };

            if let Some(entry @ (snapshot_key, _)) = snapshot_entry {
                if self.is_before(snapshot_key, pending_key) {
                    return Some(self.advance_snapshot().map(|()| entry));
                }

                if snapshot_key == pending_key
                    && let Err(error) = self.advance_snapshot()
                {
                    return Some(Err(error));
                }
            }

            self.pending_entries.next();

            if let Some(val) = pending_val {
                return Some(Ok((pending_key, val)));
            }
        }
    }
}
