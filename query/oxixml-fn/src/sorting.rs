//! Sorting with a comparison that can fail.

use std::cmp::Ordering;

/// Sorts `items`, keeping the order of those that compare equal, until a comparison fails.
///
/// [`slice::sort_by`] wants an answer to every comparison and may panic if the answers do not
/// amount to an order, so a comparison that fails cannot be answered with just anything: neither
/// that of two values of types that have no order between them, nor one that is not made because
/// the computation is [cancelled](crate::Cancellation).
///
/// # Errors
///
/// The first error of `compare`.
///
/// # Examples
///
/// ```
/// use oxixml_fn::sorting::try_sort_by;
///
/// let sorted = try_sort_by(vec![3.0, 1.0, 2.0], |a: &f64, b| a.partial_cmp(b).ok_or("NaN"))?;
/// assert_eq!(sorted, [1.0, 2.0, 3.0]);
/// assert_eq!(
///     try_sort_by(vec![1.0, f64::NAN], |a, b| a.partial_cmp(b).ok_or("NaN")),
///     Err("NaN")
/// );
/// # Ok::<(), &str>(())
/// ```
pub fn try_sort_by<T, E>(
    items: Vec<T>,
    mut compare: impl FnMut(&T, &T) -> Result<Ordering, E>,
) -> Result<Vec<T>, E> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    let mut merged = Vec::with_capacity(order.len());
    let mut width = 1;
    while width < order.len() {
        merged.clear();
        for run in order.chunks(width * 2) {
            let (left, right) = run.split_at(width.min(run.len()));
            merge(&items, left, right, &mut merged, &mut compare)?;
        }
        std::mem::swap(&mut order, &mut merged);
        width *= 2;
    }
    let mut items: Vec<Option<T>> = items.into_iter().map(Some).collect();
    Ok(order
        .into_iter()
        .filter_map(|index| items.get_mut(index).and_then(Option::take))
        .collect())
}

/// Appends the items of two sorted runs to `merged`, in order.
fn merge<T, E>(
    items: &[T],
    mut left: &[usize],
    mut right: &[usize],
    merged: &mut Vec<usize>,
    compare: &mut impl FnMut(&T, &T) -> Result<Ordering, E>,
) -> Result<(), E> {
    let mut after = |a: usize, b: usize| compare(&items[a], &items[b]).map(|o| o.is_gt());
    // Items that are in order already are what sorting is asked for most.
    if let (Some(&last), Some(&first)) = (left.last(), right.first())
        && !after(last, first)?
    {
        merged.extend_from_slice(left);
        left = &[];
    }
    while let (Some((&a, others)), Some((&b, rest))) = (left.split_first(), right.split_first()) {
        if after(a, b)? {
            merged.push(b);
            right = rest;
        } else {
            merged.push(a);
            left = others;
        }
    }
    merged.extend_from_slice(left);
    merged.extend_from_slice(right);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers without any pattern to them, the same in every run.
    fn numbers(count: usize) -> Vec<(u32, usize)> {
        let mut state = 12_345_u32;
        (0..count)
            .map(|place| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                ((state >> 16) % 50, place)
            })
            .collect()
    }

    #[test]
    fn it_sorts_as_the_standard_library_does() {
        for count in (0..70).chain([1_000]) {
            let mut expected = numbers(count);
            expected.sort_by_key(|(number, _)| *number);
            let sorted: Result<_, ()> =
                try_sort_by(numbers(count), |left, right| Ok(left.0.cmp(&right.0)));
            assert_eq!(sorted, Ok(expected));
        }
    }

    #[test]
    fn it_stops_at_the_first_failure() {
        let mut calls = 0;
        let outcome = try_sort_by(numbers(1_000), |_, _| {
            calls += 1;
            match calls {
                20 => Err("enough"),
                _ => Ok(Ordering::Greater),
            }
        });
        assert_eq!(outcome, Err("enough"));
        assert_eq!(calls, 20);
    }
}
