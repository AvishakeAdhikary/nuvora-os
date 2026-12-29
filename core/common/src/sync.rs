//! The few locks this system builds itself, together in one place so that they can be checked:
//! `tests/threads.sh` runs them with loom, which tries the orders of the threads one after the other.
#[cfg(feature = "loom")]
use loom::sync::{Arc, Condvar, Mutex, MutexGuard, atomic::AtomicUsize};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering::Relaxed;
#[cfg(not(feature = "loom"))]
use std::sync::{Arc, Condvar, Mutex, MutexGuard, atomic::AtomicUsize};

/// What a lock protects stays usable when somebody stopped in the middle: nothing here leaves half a change behind.
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Lets a few do something at the same time. The others wait.
pub struct Turns {
    most: usize,
    busy: Mutex<usize>,
    free: Condvar,
}
/// Ends when it is dropped.
pub struct Turn<'a>(&'a Turns);
impl Turns {
    #[cfg(not(feature = "loom"))]
    pub const fn new(most: usize) -> Turns {
        Turns { most, busy: Mutex::new(0), free: Condvar::new() }
    }
    #[cfg(feature = "loom")]
    pub fn new(most: usize) -> Turns {
        Turns { most, busy: Mutex::new(0), free: Condvar::new() }
    }
    pub fn take(&self) -> Turn<'_> {
        let mut n = held(&self.busy);
        while *n >= self.most {
            n = self.free.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        Turn(self)
    }
}
impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *held(&self.0.busy) -= 1;
        self.0.free.notify_one();
    }
}

/// One lock for each subject: changes to the same thing wait for each other, all others go on.
pub struct Subjects(Mutex<BTreeMap<String, Arc<Mutex<()>>>>);
impl Subjects {
    #[cfg(not(feature = "loom"))]
    pub const fn new() -> Subjects {
        Subjects(Mutex::new(BTreeMap::new()))
    }
    #[cfg(feature = "loom")]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Subjects {
        Subjects(Mutex::new(BTreeMap::new()))
    }
    /// The list itself is only held for a moment, never while waiting for a subject.
    pub fn alone<R>(&self, subject: &str, work: impl FnOnce() -> R) -> R {
        let one = held(&self.0).entry(subject.to_owned()).or_insert_with(|| Arc::new(Mutex::new(()))).clone();
        let _alone = held(&one);
        work()
    }
}
#[cfg(not(feature = "loom"))]
impl Default for Subjects {
    fn default() -> Self {
        Subjects::new()
    }
}

/// Several of the same kind. Whoever asks gets a free one, or waits for one of them.
pub struct Pool<T> {
    all: Vec<Mutex<T>>,
    /// Which one to wait for when all are busy. Only spreads the load, so any value is right.
    next: AtomicUsize,
}
impl<T> Pool<T> {
    /// At least one.
    pub fn new(all: Vec<T>) -> Pool<T> {
        assert!(!all.is_empty());
        Pool { all: all.into_iter().map(Mutex::new).collect(), next: AtomicUsize::new(0) }
    }
    pub fn get(&self) -> MutexGuard<'_, T> {
        self.all.iter().find_map(|m| m.try_lock().ok()).unwrap_or_else(|| held(&self.all[self.next.fetch_add(1, Relaxed) % self.all.len()]))
    }
}

#[cfg(all(test, feature = "loom"))]
mod tests {
    use super::*;
    use loom::cell::UnsafeCell;
    use loom::thread;

    /// Fails when two threads are inside at once, or when one does not see what the one before it did.
    struct Alone(UnsafeCell<usize>);
    // SAFETY: that nobody uses it at the same time as somebody else is what the tests find out, and loom watches it.
    unsafe impl Sync for Alone {}
    unsafe impl Send for Alone {}
    impl Alone {
        fn new() -> Alone {
            Alone(UnsafeCell::new(0))
        }
        fn enter(&self) {
            self.0.with_mut(|n| unsafe { *n += 1 });
        }
        fn count(&self) -> usize {
            self.0.with(|n| unsafe { *n })
        }
    }
    fn threads(n: usize, f: impl Fn(usize) + Send + Sync + 'static) {
        let f = Arc::new(f);
        let all: Vec<_> = (1..n).map(|i| (i, f.clone())).map(|(i, f)| thread::spawn(move || f(i))).collect();
        f(0);
        all.into_iter().for_each(|t| t.join().unwrap());
    }

    #[test]
    fn turns_never_let_in_too_many_and_forget_nobody() {
        loom::model(|| {
            let (t, a) = (Arc::new(Turns::new(1)), Arc::new(Alone::new()));
            let (u, b) = (t.clone(), a.clone());
            // Loom reports a thread that waits for ever.
            threads(3, move |_| {
                let _turn = u.take();
                b.enter();
            });
            assert_eq!((a.count(), *held(&t.busy)), (3, 0));
        });
    }
    #[test]
    fn two_turns_at_once() {
        loom::model(|| {
            let t = Arc::new(Turns::new(2));
            let u = t.clone();
            threads(3, move |_| {
                let _turn = u.take();
                assert!((1..=2).contains(&*held(&u.busy)));
            });
            assert_eq!(*held(&t.busy), 0);
        });
    }
    #[test]
    fn the_same_subject_waits() {
        loom::model(|| {
            let (s, a) = (Arc::new(Subjects::new()), Arc::new([Alone::new(), Alone::new()]));
            let b = a.clone();
            // Two change the same app, the third another one.
            threads(3, move |i| s.alone(if i < 2 { "app a" } else { "app b" }, || b[i / 2].enter()));
            assert_eq!((a[0].count(), a[1].count()), (2, 1));
        });
    }
    #[test]
    fn nobody_shares_a_reader() {
        loom::model(|| {
            let p = Arc::new(Pool::new(vec![Alone::new(), Alone::new()]));
            let q = p.clone();
            threads(3, move |_| q.get().enter());
            assert_eq!(p.all.iter().map(|a| held(a).count()).sum::<usize>(), 3);
        });
    }
}
