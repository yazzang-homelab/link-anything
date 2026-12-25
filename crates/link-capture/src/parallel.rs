//! Shares the work on one picture among a few threads.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// More threads do not make a picture noticeably faster, and leave less for everyone else.
const MOST_THREADS: usize = 8;

fn processors() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get())
}

fn threads_for(items: usize) -> usize {
    items.min(processors().clamp(1, MOST_THREADS))
}

/// The share of all processors that is busy during [`map`], from 0 to 1.
pub fn busy_share() -> f32 {
    threads_for(MOST_THREADS) as f32 / processors() as f32
}

/// Calls `work` for every item and returns the results in the same order.
pub fn map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    map_if(true, items, work)
}

/// Like [`map`], but on this thread alone if there is little to do, because starting threads takes
/// longer than that.
pub fn map_if<T: Sync, R: Send>(
    much_to_do: bool,
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = if much_to_do {
        threads_for(items.len())
    } else {
        1
    };
    if threads < 2 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    let run = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(item) = items.get(i) else { break };
        let result = work(item);
        done.lock().expect("results").push((i, result));
    };
    std::thread::scope(|scope| {
        for _ in 1..threads {
            scope.spawn(run);
        }
        run();
    });
    let mut done = done.into_inner().expect("results");
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Calls `work` for every item, which it may change.
pub fn for_each<T: Send>(items: &mut [T], work: impl Fn(&mut T) + Sync) {
    for_each_if(true, items, work);
}

/// Like [`for_each`], but on this thread alone if there is little to do.
pub fn for_each_if<T: Send>(much_to_do: bool, items: &mut [T], work: impl Fn(&mut T) + Sync) {
    let slots: Vec<Mutex<&mut T>> = items.iter_mut().map(Mutex::new).collect();
    map_if(much_to_do, &slots, |slot| {
        work(&mut slot.lock().expect("item"))
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn results_keep_their_order() {
        let items: Vec<u64> = (0..100).collect();
        let doubled = super::map(&items, |i| i * 2);
        assert_eq!(doubled, (0..100).map(|i| i * 2).collect::<Vec<_>>());
        assert!(super::map(&[] as &[u8], |_| 1).is_empty());
    }

    #[test]
    fn every_item_is_changed_once() {
        let mut items = vec![1u32; 77];
        super::for_each(&mut items, |i| *i += 1);
        assert!(items.iter().all(|i| *i == 2));
    }
}
