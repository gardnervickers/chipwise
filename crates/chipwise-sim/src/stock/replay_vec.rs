//! Snapshot buffers with shared pages for planning continuation.

use std::{ops::Index, sync::Arc};

const PAGE_LEN: usize = 64;

pub(super) enum ReplayVec<T> {
    Flat(Vec<T>),
    Shared { pages: Vec<Arc<[T]>>, len: usize },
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
            Self::Shared { len, .. } => *len,
        }
    }

    pub(super) fn last(&self) -> Option<&T> {
        match self {
            Self::Flat(items) => items.last(),
            Self::Shared { pages, .. } => pages.last()?.last(),
        }
    }

    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        let (flat, pages) = match self {
            Self::Flat(items) => (Some(items.as_slice()), &[][..]),
            Self::Shared { pages, .. } => (None, pages.as_slice()),
        };
        flat.into_iter()
            .chain(pages.iter().map(AsRef::as_ref))
            .flatten()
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
        }
    }

    pub(super) fn visit_shared(
        &self,
        visit: &mut impl FnMut(usize, usize) -> bool,
        mut children: impl FnMut(&[T], &mut dyn FnMut(usize, usize) -> bool),
    ) {
        match self {
            Self::Flat(items) => children(items, visit),
            Self::Shared { pages, .. } => {
                for page in pages {
                    let address = Arc::as_ptr(page).cast::<()>() as usize;
                    let bytes = size_of_val(page.as_ref()) + 2 * size_of::<usize>();
                    if visit(address, bytes) {
                        children(page, visit);
                    }
                }
            }
        }
    }
}

impl<T> Index<usize> for ReplayVec<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: usize) -> &Self::Output {
        match self {
            Self::Flat(items) => &items[index],
            Self::Shared { pages, .. } => &pages[index / PAGE_LEN][index % PAGE_LEN],
        }
    }
}
