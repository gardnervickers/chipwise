//! Snapshot buffers with shared pages for planning continuation.

use std::{ops::Index, sync::Arc};

pub(super) const PAGE_LEN: usize = 64;
// A directory entry covers this many existing ray pages.
const GROUP_PAGES: usize = PAGE_LEN;
type PageGroup<T> = Arc<[Arc<[T]>]>;

pub(super) enum ReplayVec<T> {
    Flat(Vec<T>),
    Live(Arc<Vec<T>>),
    Shared {
        pages: Vec<Arc<[T]>>,
        len: usize,
    },
    Indexed {
        groups: Arc<[PageGroup<T>]>,
        len: usize,
    },
}

/// Copies an ordinary flat buffer and shares immutable live buffers or pages.
impl<T: Clone> Clone for ReplayVec<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Flat(items) => Self::Flat(items.clone()),
            Self::Live(items) => Self::Live(items.clone()),
            Self::Shared { pages, len } => Self::Shared {
                pages: pages.clone(),
                len: *len,
            },
            Self::Indexed { groups, len } => Self::Indexed {
                groups: groups.clone(),
                len: *len,
            },
        }
    }
}

impl<T> From<Vec<T>> for ReplayVec<T> {
    fn from(value: Vec<T>) -> Self {
        Self::Flat(value)
    }
}

impl<T> ReplayVec<T> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Flat(items) => items.len(),
            Self::Live(items) => items.len(),
            Self::Shared { len, .. } | Self::Indexed { len, .. } => *len,
        }
    }

    /// Shared identity of a page, addressed by page number.
    pub(super) fn page(&self, index: usize) -> Option<&Arc<[T]>> {
        match self {
            Self::Flat(_) | Self::Live(_) => None,
            Self::Shared { pages, .. } => pages.get(index),
            Self::Indexed { groups, .. } => {
                groups.get(index / GROUP_PAGES)?.get(index % GROUP_PAGES)
            }
        }
    }

    /// Compare immutable grids on the same lattice. Unmodified directory
    /// groups and pages need no element comparisons. Mixed representations
    /// still identify every changed element, including after a dense replay.
    pub(super) fn visit_changed(
        &self,
        previous: &Self,
        identical: impl Fn(&T, &T) -> bool,
        mut visit: impl FnMut(usize, &T, &T),
    ) {
        assert_eq!(self.len(), previous.len());
        if let (Self::Live(a), Self::Live(b)) = (self, previous)
            && Arc::ptr_eq(a, b)
        {
            return;
        }
        let pages = self.len().div_ceil(PAGE_LEN);
        for group in 0..pages.div_ceil(GROUP_PAGES) {
            if let (Self::Indexed { groups: a, .. }, Self::Indexed { groups: b, .. }) =
                (self, previous)
                && Arc::ptr_eq(&a[group], &b[group])
            {
                continue;
            }
            for page in group * GROUP_PAGES..((group + 1) * GROUP_PAGES).min(pages) {
                if let Some((a, b)) = self.page(page).zip(previous.page(page))
                    && Arc::ptr_eq(a, b)
                {
                    continue;
                }
                for index in page * PAGE_LEN..((page + 1) * PAGE_LEN).min(self.len()) {
                    let (before, after) = (&previous[index], &self[index]);
                    if !identical(before, after) {
                        visit(index, before, after);
                    }
                }
            }
        }
    }

    pub(super) fn last(&self) -> Option<&T> {
        self.len().checked_sub(1).map(|index| &self[index])
    }

    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        let (flat, pages, groups) = match self {
            Self::Flat(items) => (items.as_slice(), &[][..], &[][..]),
            Self::Live(items) => (items.as_slice(), &[][..], &[][..]),
            Self::Shared { pages, .. } => (&[][..], pages.as_slice(), &[][..]),
            Self::Indexed { groups, .. } => (&[][..], &[][..], groups.as_ref()),
        };
        flat.iter()
            .chain(pages.iter().flat_map(AsRef::as_ref))
            .chain(
                groups
                    .iter()
                    .flat_map(|group| group.iter().flat_map(AsRef::as_ref)),
            )
    }

    pub(super) fn share(
        items: Vec<T>,
        previous: Option<&Self>,
        identical: impl Fn(&T, &T) -> bool,
    ) -> Self {
        let old = match previous {
            Some(Self::Shared { pages, .. }) => pages.as_slice(),
            _ => &[],
        };
        let len = items.len();
        let mut items = items.into_iter();
        let mut pages = Vec::with_capacity(len.div_ceil(PAGE_LEN));
        for index in 0..len.div_ceil(PAGE_LEN) {
            let count = items.len().min(PAGE_LEN);
            let chunk = &items.as_slice()[..count];
            let same = old.get(index).filter(|page| {
                page.len() == count && page.iter().zip(chunk).all(|(a, b)| identical(a, b))
            });
            let page = match same {
                Some(page) => {
                    drop(items.nth(count - 1));
                    page.clone()
                }
                None => items.by_ref().take(count).collect(),
            };
            pages.push(page);
        }
        Self::Shared { pages, len }
    }

    /// Update sorted, unique ray indices, cloning only the touched pages and
    /// their small index groups. The ordinary replay keeps its flat directory.
    pub(super) fn replace_sorted(&self, replacements: Vec<(usize, T)>) -> Self
    where
        T: Clone,
    {
        let mut groups = match self {
            Self::Indexed { groups, .. } => groups.clone(),
            Self::Shared { pages, .. } => pages.chunks(GROUP_PAGES).map(Arc::from).collect(),
            Self::Flat(_) | Self::Live(_) => self
                .flat_items()
                .chunks(PAGE_LEN * GROUP_PAGES)
                .map(|group| group.chunks(PAGE_LEN).map(Arc::from).collect())
                .collect(),
        };
        let mut replacements = replacements.into_iter().peekable();
        while let Some(&(index, _)) = replacements.peek() {
            let group_index = index / (PAGE_LEN * GROUP_PAGES);
            let group = Arc::make_mut(&mut Arc::make_mut(&mut groups)[group_index]);
            while let Some(&(index, _)) = replacements.peek() {
                let page_index = index / PAGE_LEN;
                if page_index / GROUP_PAGES != group_index {
                    break;
                }
                let page = Arc::make_mut(&mut group[page_index % GROUP_PAGES]);
                while let Some((i, value)) =
                    replacements.next_if(|&(i, _)| i / PAGE_LEN == page_index)
                {
                    page[i % PAGE_LEN] = value;
                }
            }
        }
        Self::Indexed {
            groups,
            len: self.len(),
        }
    }

    pub(super) fn append(previous: Option<&Self>, appended: impl Iterator<Item = T>) -> Self
    where
        T: Clone,
    {
        let (complete, tail): (&[Arc<[T]>], &[T]) = match previous {
            Some(Self::Shared { pages, .. }) => match pages.split_last() {
                Some((last, prefix)) if last.len() < PAGE_LEN => (prefix, last),
                _ => (pages, &[]),
            },
            Some(Self::Flat(items)) => (&[], items.as_slice()),
            Some(Self::Live(items)) => (&[], items.as_slice()),
            Some(Self::Indexed { groups, len }) => {
                let previous = Self::Shared {
                    pages: groups
                        .iter()
                        .flat_map(|group| group.iter().cloned())
                        .collect(),
                    len: *len,
                };
                return Self::append(Some(&previous), appended);
            }
            None => (&[], &[]),
        };
        let mut pages = complete.to_vec();
        let mut len = pages.len() * PAGE_LEN;
        let mut items = tail.iter().cloned().chain(appended);
        loop {
            let page: Arc<[T]> = items.by_ref().take(PAGE_LEN).collect();
            if page.is_empty() {
                break;
            }
            len += page.len();
            pages.push(page);
        }
        Self::Shared { pages, len }
    }

    pub(super) fn private_bytes(&self) -> usize {
        match self {
            Self::Flat(items) => items.capacity() * size_of::<T>(),
            Self::Shared { pages, .. } => pages.capacity() * size_of::<Arc<[T]>>(),
            Self::Indexed { .. } | Self::Live(_) => 0,
        }
    }

    pub(super) fn visit_shared(
        &self,
        visit: &mut impl FnMut(usize, usize) -> bool,
        mut children: impl FnMut(&[T], &mut dyn FnMut(usize, usize) -> bool),
    ) {
        let mut page = |page: &Arc<[T]>, visit: &mut dyn FnMut(usize, usize) -> bool| {
            let bytes = size_of_val(page.as_ref()) + 2 * size_of::<usize>();
            if visit(Arc::as_ptr(page).cast::<()>() as usize, bytes) {
                children(page, visit);
            }
        };
        match self {
            Self::Flat(items) => children(items, visit),
            Self::Live(items) => {
                let bytes = items.capacity() * size_of::<T>()
                    + size_of::<Vec<T>>()
                    + 2 * size_of::<usize>();
                if visit(Arc::as_ptr(items) as usize, bytes) {
                    children(items, visit);
                }
            }
            Self::Shared { pages, .. } => {
                for item in pages {
                    page(item, visit);
                }
            }
            Self::Indexed { groups, .. } => {
                let bytes = size_of_val(groups.as_ref()) + 2 * size_of::<usize>();
                if visit(Arc::as_ptr(groups).cast::<()>() as usize, bytes) {
                    for group in groups.iter() {
                        let bytes = size_of_val(group.as_ref()) + 2 * size_of::<usize>();
                        if visit(Arc::as_ptr(group).cast::<()>() as usize, bytes) {
                            for item in group.iter() {
                                page(item, visit);
                            }
                        }
                    }
                }
            }
        }
    }

    fn flat_items(&self) -> &[T] {
        match self {
            Self::Flat(items) => items,
            Self::Live(items) => items,
            _ => unreachable!("a flat buffer"),
        }
    }
}

impl<T> Index<usize> for ReplayVec<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: usize) -> &Self::Output {
        match self {
            Self::Flat(items) => &items[index],
            Self::Live(items) => &items[index],
            Self::Shared { pages, .. } => &pages[index / PAGE_LEN][index % PAGE_LEN],
            Self::Indexed { groups, .. } => {
                let page = index / PAGE_LEN;
                &groups[page / GROUP_PAGES][page % GROUP_PAGES][index % PAGE_LEN]
            }
        }
    }
}
