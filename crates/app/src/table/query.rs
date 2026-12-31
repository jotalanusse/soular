use std::cmp::Ordering;
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sort<C> {
    pub(crate) column: C,
    pub(crate) is_descending: bool,
}

impl<C: Copy + Eq> Sort<C> {
    pub(crate) fn compare<T: Ord + Copy>(&self, left: T, right: T) -> Ordering {
        if self.is_descending {
            right.cmp(&left)
        } else {
            left.cmp(&right)
        }
    }

    pub(crate) fn compare_optional<T: Ord + Copy>(
        &self,
        left: Option<T>,
        right: Option<T>,
    ) -> Ordering {
        match (left, right) {
            (Some(a), Some(b)) => self.compare(a, b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }

    pub(crate) fn compare_ratio(self, left: (u64, u64), right: (u64, u64)) -> Ordering {
        let (a, total_a) = left;
        let (b, total_b) = right;
        self.compare_optional(
            (total_a != 0).then(|| u128::from(a) * u128::from(total_b)),
            (total_b != 0).then(|| u128::from(b) * u128::from(total_a)),
        )
    }

    pub(super) fn next(self, initial: Self) -> Self {
        if self.column == initial.column {
            Self {
                is_descending: !self.is_descending,
                ..self
            }
        } else {
            initial
        }
    }
}

pub(crate) struct Page<T> {
    pub(crate) rows: Vec<T>,
    pub(crate) page_count: usize,
}

impl<T> Page<T> {
    pub(crate) fn from_iter(items: impl Iterator<Item = T>, page: usize, page_size: usize) -> Self {
        let offset = page.saturating_mul(page_size);
        let (lower, upper) = items.size_hint();
        if upper == Some(lower) {
            return Self {
                rows: items.skip(offset).take(page_size).collect(),
                page_count: lower.div_ceil(page_size),
            };
        }
        let mut total = 0_usize;
        let mut rows = Vec::new();
        for item in items {
            if total >= offset && rows.len() < page_size {
                rows.push(item);
            }
            total += 1;
        }
        Self {
            rows,
            page_count: total.div_ceil(page_size),
        }
    }
}

pub(crate) struct Query<C: 'static> {
    pub(crate) page: usize,
    pub(crate) sort: Sort<C>,
    pub(crate) search: String,
    pub(crate) searchable: &'static [C],
}

impl<C: Copy> Query<C> {
    pub(crate) fn new(page: usize, sort: Sort<C>) -> Self {
        Self {
            page,
            sort,
            search: String::new(),
            searchable: &[],
        }
    }

    pub(crate) fn search(mut self, search: &str, columns: &'static [C]) -> Self {
        search.trim().clone_into(&mut self.search);
        self.searchable = columns;
        self
    }

    pub(crate) fn in_memory<'a, T>(
        &self,
        data: &'a [T],
        page_size: NonZeroUsize,
        matches: impl Fn(C, &T, &str) -> bool,
        compare: impl Fn(C, &T, &T) -> Ordering,
    ) -> (usize, Page<&'a T>) {
        let term = self.search.to_lowercase();
        let mut rows: Vec<_> = data
            .iter()
            .filter(|item| {
                term.is_empty()
                    || self
                        .searchable
                        .iter()
                        .any(|column| matches(*column, item, &term))
            })
            .collect();
        rows.sort_by(|left, right| {
            let order = compare(self.sort.column, left, right);
            if self.sort.is_descending {
                order.reverse()
            } else {
                order
            }
        });
        let page = self.page.min(rows.len().saturating_sub(1) / page_size);
        (
            page,
            Page::from_iter(rows.into_iter(), page, page_size.get()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Field {
        Name,
        Group,
    }

    #[test]
    fn repeating_a_column_reverses_it_and_switching_uses_its_declared_order() {
        let name = Sort {
            column: Field::Name,
            is_descending: false,
        };
        let group = Sort {
            column: Field::Group,
            is_descending: true,
        };
        assert!(name.next(name).is_descending);
        assert_eq!(name.next(name).next(name), name);
        assert_eq!(name.next(group), group);
        assert_eq!(group.next(name), name);
    }

    #[test]
    fn memory_filter_excludes_hidden_fields_and_clamps_the_last_page_after_removal() {
        let entries = [
            ("zed", "red"),
            ("red", "blue"),
            ("fred", "green"),
            ("red", "gold"),
        ];
        let sort = Sort {
            column: Field::Name,
            is_descending: false,
        };
        let query = Query::new(1, sort).search("  RED  ", &[Field::Name]);
        let page = |slice| {
            query.in_memory(
                slice,
                NonZeroUsize::new(2).unwrap(),
                |field, row: &(&str, &str), term| match field {
                    Field::Name => row.0.contains(term),
                    Field::Group => row.1.contains(term),
                },
                |_, a, b| a.0.cmp(b.0),
            )
        };
        let (index, last) = page(&entries);
        assert_eq!(index, 1);
        assert_eq!(last.rows, [&entries[3]]);
        assert_eq!(last.page_count, 2);
        let (index, smaller) = page(&entries[..3]);
        assert_eq!(index, 0);
        assert_eq!(smaller.rows, [&entries[2], &entries[1]]);
        assert_eq!(smaller.page_count, 1);
        let (index, empty) = page(&entries[..1]);
        assert_eq!(index, 0);
        assert_eq!(empty.rows.len(), 0);
        assert_eq!(empty.page_count, 0);
    }

    #[test]
    fn filtered_iterators_keep_exact_page_counts_before_and_beyond_the_last_page() {
        let page = |index| Page::from_iter((0..12).filter(|value| value % 2 == 0), index, 2);
        assert_eq!(page(0).page_count, 3);
        assert_eq!(page(2).rows, [8, 10]);
        let beyond = page(usize::MAX);
        assert_eq!(beyond.rows, [] as [i32; 0]);
        assert_eq!(beyond.page_count, 3);
    }
}
