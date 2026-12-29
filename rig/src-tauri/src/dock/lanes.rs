//! Threads for what may never answer: a drive that is away, a player that hangs. There is one of
//! each for all of Ace Rig, so a dock that starts anew leaves none behind.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() + Send>;

/// Does one job after another. A stuck one holds up only those behind it.
pub struct Lane {
    name: &'static str,
    jobs: OnceLock<Option<Sender<Job>>>,
}

/// Pictures of apps and files on the drives in this PC.
pub static NEAR: Lane = Lane::new("dock-near");
/// Those on other drives, which may be away.
pub static FAR: Lane = Lane::new("dock-far");

impl Lane {
    pub const fn new(name: &'static str) -> Lane {
        Lane { name, jobs: OnceLock::new() }
    }

    pub fn run(&'static self, job: impl FnOnce() + Send + 'static) {
        let jobs = self.jobs.get_or_init(|| {
            let (send, jobs) = mpsc::channel::<Job>();
            let work = move || {
                #[cfg(windows)]
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                }
                for job in jobs {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            };
            std::thread::Builder::new().name(self.name.into()).spawn(work).ok().map(|_| send)
        });
        if let Some(jobs) = jobs {
            let _ = jobs.send(Box::new(job));
        }
    }
}

struct Heard<T> {
    /// A question is out.
    asking: bool,
    last: Option<(T, Instant)>,
}

/// Asks one question over and over on a thread of its own, and never waits long for the answer.
pub struct Asker<T> {
    ask: Sender<()>,
    heard: Arc<(Mutex<Heard<T>>, Condvar)>,
}

impl<T: Clone + Send + 'static> Asker<T> {
    pub fn new(name: &str, mut look: impl FnMut() -> T + Send + 'static) -> Asker<T> {
        let (ask, asked) = mpsc::channel();
        let heard = Arc::new((Mutex::new(Heard { asking: false, last: None }), Condvar::new()));
        let to = heard.clone();
        let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
            #[cfg(windows)]
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            for () in asked {
                let now = look();
                let mut h = to.0.lock().unwrap_or_else(|e| e.into_inner());
                (h.asking, h.last) = (false, Some((now, Instant::now())));
                to.1.notify_all();
            }
        });
        Asker { ask, heard }
    }

    /// The answer, if it comes within `wait`, or else the last one, if that is no older than `keep`.
    /// While a question is out no other is asked.
    pub fn get(&self, wait: Duration, keep: Duration) -> Option<T> {
        let mut h = self.heard.0.lock().unwrap_or_else(|e| e.into_inner());
        if !std::mem::replace(&mut h.asking, true) && self.ask.send(()).is_err() {
            return None;
        }
        let (h, _) = self.heard.1.wait_timeout_while(h, wait, |h| h.asking).unwrap_or_else(|e| e.into_inner());
        h.last.as_ref().filter(|l| l.1.elapsed() <= wait + keep).map(|l| l.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_stuck_lane_holds_up_no_other_and_a_mistake_ends_none() {
        static ONE: Lane = Lane::new("test-one");
        static TWO: Lane = Lane::new("test-two");
        let (free, held) = mpsc::channel::<()>();
        let (done, came) = mpsc::channel();
        ONE.run(move || held.recv().unwrap());
        let d = done.clone();
        ONE.run(move || d.send(1).unwrap());
        TWO.run(|| panic!("on purpose"));
        TWO.run(move || done.send(2).unwrap());
        let next = || came.recv_timeout(Duration::from_secs(8)).unwrap();
        assert_eq!(next(), 2);
        assert!(came.try_recv().is_err());
        free.send(()).unwrap();
        assert_eq!(next(), 1);
    }

    #[test]
    fn an_answer_that_does_not_come_is_not_waited_for_and_not_asked_again() {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        let (free, held) = mpsc::channel::<()>();
        let (began, begins) = mpsc::channel();
        let a = Asker::new("test-asker", move || {
            let n = ASKED.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                began.send(()).unwrap();
                held.recv().unwrap();
            }
            n
        });
        let (short, long) = (Duration::from_millis(30), Duration::from_secs(8));
        assert_eq!(a.get(long, Duration::ZERO), Some(0));
        let begun = Instant::now();
        assert_eq!(a.get(short, long), Some(0), "the last one, for a while");
        for _ in 0..5 {
            assert_eq!(a.get(short, Duration::ZERO), None);
        }
        assert!(begun.elapsed() < Duration::from_secs(4));
        // Its thread may be late to the question on a busy PC: counted once it has got there.
        begins.recv_timeout(long).unwrap();
        assert_eq!(ASKED.load(Ordering::SeqCst), 2);
        free.send(()).unwrap();
        // The late answer counts. Seen where it is kept: to ask here would be a race with the
        // asker's thread, and get this answer or already the next.
        let heard = a.heard.0.lock().unwrap();
        let (heard, _) = a.heard.1.wait_timeout_while(heard, long, |h| h.asking).unwrap();
        assert_eq!(heard.last.as_ref().map(|l| l.0), Some(1));
        drop(heard);
        // And then it goes on.
        assert_eq!(a.get(long, long), Some(2));
    }
}