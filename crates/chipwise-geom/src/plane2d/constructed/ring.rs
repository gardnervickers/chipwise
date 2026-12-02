//! Stable slots for deleting vertices without shifting the remaining ring.

pub(in crate::plane2d) struct RingLinks {
    links: Vec<[usize; 2]>,
    first: usize,
    len: usize,
}

impl RingLinks {
    pub(in crate::plane2d) fn new(len: usize) -> Self {
        Self {
            links: (0..len)
                .map(|i| [if i == 0 { len - 1 } else { i - 1 }, (i + 1) % len])
                .collect(),
            first: 0,
            len,
        }
    }

    pub(in crate::plane2d) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn clear(&mut self) {
        self.len = 0;
    }

    pub(in crate::plane2d) fn first(&self) -> usize {
        self.first
    }

    pub(super) fn rotate(&mut self, first: usize) {
        self.first = first;
    }

    pub(in crate::plane2d) fn prev(&self, slot: usize) -> usize {
        self.links[slot][0]
    }

    pub(in crate::plane2d) fn next(&self, slot: usize) -> usize {
        self.links[slot][1]
    }

    pub(in crate::plane2d) fn remove(&mut self, slot: usize) {
        let [prev, next] = self.links[slot];
        self.links[prev][1] = next;
        self.links[next][0] = prev;
        if self.first == slot {
            self.first = next;
        }
        self.len -= 1;
    }

    pub(in crate::plane2d) fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(self.first), |&i| Some(self.next(i))).take(self.len)
    }
}
