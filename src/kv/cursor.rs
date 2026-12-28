use std::collections::BTreeMap;
use std::iter::Peekable;
use std::ops::Bound;

use super::read_set::{KeyRange, ReadSet};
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

pub struct RecordingCursor<'a> {
    cursor: CombinedCursor<'a>,
    read_set: &'a ReadSet,

    seek_key: Vec<u8>,
    comparison: Comparison,

    last_key: Option<&'a [u8]>,
    has_reached_end: bool,
}

impl<'a> RecordingCursor<'a> {
    pub fn new(
        cursor: CombinedCursor<'a>,
        read_set: &'a ReadSet,
        seek_key: &[u8],
        comparison: Comparison,
    ) -> RecordingCursor<'a> {
        RecordingCursor {
            cursor,
            read_set,
            seek_key: seek_key.to_vec(),
            comparison,
            last_key: None,
            has_reached_end: false,
        }
    }
}

impl<'a> Iterator for RecordingCursor<'a> {
    type Item = Result<(&'a [u8], &'a [u8])>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.cursor.next();

        match entry {
            Some(Ok((key, _))) => self.last_key = Some(key),
            None => self.has_reached_end = true,
            Some(Err(_)) => {}
        }

        entry
    }
}

impl Drop for RecordingCursor<'_> {
    fn drop(&mut self) {
        let last_read_bound = match (self.has_reached_end, self.last_key) {
            (true, _) => Bound::Unbounded,
            (false, Some(last_key)) => Bound::Included(last_key.to_vec()),
            (false, None) => return,
        };
        let seek_bound = Bound::Included(std::mem::take(&mut self.seek_key));

        let range = match self.comparison {
            Comparison::Greater | Comparison::GreaterEqual => {
                KeyRange::new(seek_bound, last_read_bound)
            }
            Comparison::Less | Comparison::LessEqual => KeyRange::new(last_read_bound, seek_bound),
        };

        self.read_set.record(range);
    }
}
