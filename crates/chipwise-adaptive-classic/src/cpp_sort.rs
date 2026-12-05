// SPDX-License-Identifier: LGPL-2.1-or-later

/**************************************************************************
 *   Copyright (c) 2018 Kresimir Tusek <kresimir.tusek@gmail.com>          *
 *                                                                         *
 *   This file is part of the FreeCAD CAx development system.              *
 *                                                                         *
 *   This library is free software; you can redistribute it and/or         *
 *   modify it under the terms of the GNU Library General Public           *
 *   License as published by the Free Software Foundation; either          *
 *   version 2 of the License, or (at your option) any later version.      *
 *                                                                         *
 *   This library  is distributed in the hope that it will be useful,      *
 *   but WITHOUT ANY WARRANTY; without even the implied warranty of        *
 *   MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the         *
 *   GNU Library General Public License for more details.                  *
 *                                                                         *
 *   You should have received a copy of the GNU Library General Public     *
 *   License along with this library; see the file COPYING.LIB. If not,    *
 *   write to the Free Software Foundation, Inc., 59 Temple Place,         *
 *   Suite 330, Boston, MA  02111-1307, USA                                *
 *                                                                         *
 ***************************************************************************/

// Translated to Rust for Chipwise as a companion to FreeCAD
// src/Mod/CAM/libarea/Adaptive.cpp.
//
// Upstream sorts with `std::sort` and comparators that leave ties (equal keys with
// different payloads). `std::sort` is not stable, so the order of tied elements is
// part of the observable behaviour. This module reproduces the libstdc++
// (GCC) introsort exactly: median-of-three unguarded partition, a heap sort
// fallback at depth 2*floor(log2(n)), and a final insertion sort with threshold 16.

const S_THRESHOLD: usize = 16;

/// `std::sort(v.begin(), v.end(), comp)` with libstdc++ semantics.
pub(crate) fn cpp_sort<T: Clone, F: FnMut(&T, &T) -> bool>(v: &mut [T], mut comp: F) {
    let n = v.len();
    if n > 1 {
        let lg = (usize::BITS - 1 - n.leading_zeros()) as usize; // std::__lg
        introsort_loop(v, 0, n, lg * 2, &mut comp);
        final_insertion_sort(v, 0, n, &mut comp);
    }
}

fn introsort_loop<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    mut last: usize,
    mut depth_limit: usize,
    comp: &mut F,
) {
    while last - first > S_THRESHOLD {
        if depth_limit == 0 {
            // std::__partial_sort(first, last, last): heap select + sort_heap
            make_heap(v, first, last, comp);
            sort_heap(v, first, last, comp);
            return;
        }
        depth_limit -= 1;
        let cut = unguarded_partition_pivot(v, first, last, comp);
        introsort_loop(v, cut, last, depth_limit, comp);
        last = cut;
    }
}

fn move_median_to_first<T, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    result: usize,
    a: usize,
    b: usize,
    c: usize,
    comp: &mut F,
) {
    if comp(&v[a], &v[b]) {
        if comp(&v[b], &v[c]) {
            v.swap(result, b);
        } else if comp(&v[a], &v[c]) {
            v.swap(result, c);
        } else {
            v.swap(result, a);
        }
    } else if comp(&v[a], &v[c]) {
        v.swap(result, a);
    } else if comp(&v[b], &v[c]) {
        v.swap(result, c);
    } else {
        v.swap(result, b);
    }
}

fn unguarded_partition<T, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    mut first: usize,
    mut last: usize,
    pivot: usize,
    comp: &mut F,
) -> usize {
    loop {
        while comp(&v[first], &v[pivot]) {
            first += 1;
        }
        last -= 1;
        while comp(&v[pivot], &v[last]) {
            last -= 1;
        }
        if first >= last {
            return first;
        }
        v.swap(first, last);
        first += 1;
    }
}

fn unguarded_partition_pivot<T, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    last: usize,
    comp: &mut F,
) -> usize {
    let mid = first + (last - first) / 2;
    move_median_to_first(v, first, first + 1, mid, last - 1, comp);
    unguarded_partition(v, first + 1, last, first, comp)
}

fn insertion_sort<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    last: usize,
    comp: &mut F,
) {
    if first == last {
        return;
    }
    for i in first + 1..last {
        if comp(&v[i], &v[first]) {
            let val = v[i].clone();
            // move_backward(first, i, i + 1)
            let mut k = i;
            while k > first {
                v[k] = v[k - 1].clone();
                k -= 1;
            }
            v[first] = val;
        } else {
            unguarded_linear_insert(v, i, comp);
        }
    }
}

fn unguarded_linear_insert<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    mut last: usize,
    comp: &mut F,
) {
    let val = v[last].clone();
    let mut next = last - 1;
    while comp(&val, &v[next]) {
        v[last] = v[next].clone();
        last = next;
        next -= 1;
    }
    v[last] = val;
}

fn unguarded_insertion_sort<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    last: usize,
    comp: &mut F,
) {
    for i in first..last {
        unguarded_linear_insert(v, i, comp);
    }
}

fn final_insertion_sort<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    last: usize,
    comp: &mut F,
) {
    if last - first > S_THRESHOLD {
        insertion_sort(v, first, first + S_THRESHOLD, comp);
        unguarded_insertion_sort(v, first + S_THRESHOLD, last, comp);
    } else {
        insertion_sort(v, first, last, comp);
    }
}

// --- heap (std::__make_heap / __sort_heap / __adjust_heap / __push_heap) ---

fn push_heap<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    mut hole_index: usize,
    top_index: usize,
    value: T,
    comp: &mut F,
) {
    let mut parent = hole_index.wrapping_sub(1) / 2;
    while hole_index > top_index && comp(&v[first + parent], &value) {
        v[first + hole_index] = v[first + parent].clone();
        hole_index = parent;
        parent = hole_index.wrapping_sub(1) / 2;
    }
    v[first + hole_index] = value;
}

fn adjust_heap<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    mut hole_index: usize,
    len: usize,
    value: T,
    comp: &mut F,
) {
    let top_index = hole_index;
    let mut second_child = hole_index;
    while second_child < (len - 1) / 2 {
        second_child = 2 * (second_child + 1);
        if comp(&v[first + second_child], &v[first + second_child - 1]) {
            second_child -= 1;
        }
        v[first + hole_index] = v[first + second_child].clone();
        hole_index = second_child;
    }
    if (len & 1) == 0 && second_child == (len - 2) / 2 {
        second_child = 2 * (second_child + 1);
        v[first + hole_index] = v[first + second_child - 1].clone();
        hole_index = second_child - 1;
    }
    push_heap(v, first, hole_index, top_index, value, comp);
}

fn make_heap<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    last: usize,
    comp: &mut F,
) {
    if last - first < 2 {
        return;
    }
    let len = last - first;
    let mut parent = (len - 2) / 2;
    loop {
        let value = v[first + parent].clone();
        adjust_heap(v, first, parent, len, value, comp);
        if parent == 0 {
            return;
        }
        parent -= 1;
    }
}

fn sort_heap<T: Clone, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    first: usize,
    mut last: usize,
    comp: &mut F,
) {
    while last - first > 1 {
        last -= 1;
        // __pop_heap(first, last, last)
        let value = v[last].clone();
        v[last] = v[first].clone();
        adjust_heap(v, first, 0, last - first, value, comp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FNV-1a hashes of the payload order after `std::sort` by key only, as produced by
    /// libstdc++ (GCC 16.2) for the same LCG input: (n, key modulus, hash).
    const LIBSTDCXX: &[(usize, u64, u64)] = &[
        (0, 3, 1469598103934665603),
        (0, 7, 1469598103934665603),
        (0, 1000000, 1469598103934665603),
        (1, 3, 4953163356653287321),
        (1, 7, 4953163356653287321),
        (1, 1000000, 4953163356653287321),
        (2, 3, 11126444148914698056),
        (2, 7, 11126444148914698056),
        (2, 1000000, 11125488673309971922),
        (3, 3, 12195995521320448702),
        (3, 7, 11572782435010236528),
        (3, 1000000, 11570871483800784260),
        (5, 3, 17419182068926136861),
        (5, 7, 4737056224033811289),
        (5, 1000000, 9493845673028719783),
        (16, 3, 6020821354635761303),
        (16, 7, 3954986179380058233),
        (16, 1000000, 13443774391125900849),
        (17, 3, 369266852093984089),
        (17, 7, 4421800021887105089),
        (17, 1000000, 13767235719400027963),
        (18, 3, 1488447691319381000),
        (18, 7, 14017933660492933332),
        (18, 1000000, 7116280727189556204),
        (31, 3, 7278572457680339622),
        (31, 7, 11411093483227225610),
        (31, 1000000, 9157893279422850558),
        (33, 3, 18164670021889868379),
        (33, 7, 10312526333416453189),
        (33, 1000000, 14628790763027476269),
        (64, 3, 16258832609421211253),
        (64, 7, 213479326368891277),
        (64, 1000000, 3223398294474200185),
        (100, 3, 2560503247952839363),
        (100, 7, 6868230788876652623),
        (100, 1000000, 4055420982887190157),
        (257, 3, 1877682870399307787),
        (257, 7, 6977351953685811723),
        (257, 1000000, 10383731482616147385),
        (1000, 3, 18355633926470589625),
        (1000, 7, 17527966331190245581),
        (1000, 1000000, 15069343340541157465),
        (5000, 3, 7094622797793154785),
        (5000, 7, 14472454024508401803),
        (5000, 1000000, 15152228900083980147),
    ];

    #[test]
    fn tie_order_matches_libstdcxx() {
        let mut x: u64 = 12345;
        for &(n, m, expected) in LIBSTDCXX {
            let mut v: Vec<(i32, usize)> = (0..n)
                .map(|i| {
                    x = x
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (((x >> 33) % m) as i32, i)
                })
                .collect();
            cpp_sort(&mut v, |a, b| a.0 < b.0);
            assert!(v.windows(2).all(|w| w[0].0 <= w[1].0));
            let mut h: u64 = 1469598103934665603;
            for p in &v {
                h ^= p.1 as u64;
                h = h.wrapping_mul(1099511628211);
            }
            assert_eq!(h, expected, "n={n} m={m}");
        }
    }

    #[test]
    fn heap_fallback_sorts() {
        let mut v: Vec<i32> = (0..2000).map(|i| (i * 7919) % 2000).collect();
        make_heap(&mut v, 0, 2000, &mut |a: &i32, b: &i32| a < b);
        sort_heap(&mut v, 0, 2000, &mut |a: &i32, b: &i32| a < b);
        assert!(v.windows(2).all(|w| w[0] <= w[1]));
    }
}
