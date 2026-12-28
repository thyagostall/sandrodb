use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Bound;

pub struct KeyRange {
    start: Bound<Vec<u8>>,
    end: Bound<Vec<u8>>,
}

impl KeyRange {
    pub fn new(start: Bound<Vec<u8>>, end: Bound<Vec<u8>>) -> KeyRange {
        KeyRange { start, end }
    }

    pub fn from_key(key: &[u8]) -> KeyRange {
        KeyRange::new(Bound::Included(key.to_vec()), Bound::Included(key.to_vec()))
    }

    fn overlaps(&self, keys: &BTreeSet<Vec<u8>>) -> bool {
        keys.range::<Vec<u8>, _>((self.start.as_ref(), self.end.as_ref()))
            .next()
            .is_some()
    }
}

#[derive(Default)]
pub struct ReadSet {
    ranges: RefCell<Vec<KeyRange>>,
}

impl ReadSet {
    pub fn record(&self, range: KeyRange) {
        self.ranges.borrow_mut().push(range);
    }

    pub fn overlaps(&self, keys: &BTreeSet<Vec<u8>>) -> bool {
        self.ranges
            .borrow()
            .iter()
            .any(|range| range.overlaps(keys))
    }
}
