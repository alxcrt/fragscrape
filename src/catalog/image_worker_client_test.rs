//! Tests of the service's side of the worker. The TypeScript has no tests of its own for
//! imageWorkerClient.ts: the Jest tests of the service replace `matteInWorker` and
//! `sealInWorker`, which is what [`stand_in`] is for. Here the worker is a real process:
//! this test program started again, told (through its environment) to be the worker, with
//! a model that is pretended. So these tests wait for something real, on the real clock,
//! and each wait is short.

use std::io::Read;
use std::time::Duration;

use super::*;

/// The name of the "test" that is the worker, as the test program is asked for it.
pub(super) const WORKER: &str = "catalog::image_worker_client::tests::is_the_worker_when_these_tests_start_it";

/// Tells the test program to be the worker: the milliseconds after which it ends, idle
/// (0: never), and after a colon, the milliseconds it waits before it reads its requests.
const ROLE: &str = "FRAGSCRAPE_TEST_IMAGE_WORKER";

/// Standard input, read only after a while: a worker that has ended, idle, before the
/// request in its pipe got to it.
struct Late<R> {
    input: R,
    wait: Option<Duration>,
}

impl<R: Read> Read for Late<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(wait) = self.wait.take() {
            std::thread::sleep(wait);
        }
        self.input.read(buffer)
    }
}

/// The model of the tests. The picture says what it does: `level:200` is a mask of 200s,
/// `sleep:500:9` takes 500 milliseconds over a mask of 9s, `echo...` gives the picture
/// back as the mask, `priority` the worker's CPU priority, `none` no mask and a line in the
/// log; `panic` falls over and `exit` takes the whole worker down.
fn pretend(image: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    if image.starts_with(b"echo") {
        return Some(image.to_vec());
    }
    let text = String::from_utf8_lossy(image);
    let words: Vec<&str> = text.split(':').collect();
    let number = |at: usize| words.get(at).and_then(|word| word.parse::<u64>().ok()).unwrap_or(0);
    let level = match words[0] {
        "level" => number(1),
        "sleep" => {
            std::thread::sleep(Duration::from_millis(number(1)));
            number(2)
        }
        "priority" => rustix::process::getpriority_process(None).map_or(255, |nice| nice.unsigned_abs().into()),
        "none" => {
            logger::warn("Background model failed: pretended");
            return None;
        }
        "panic" => panic!("the pretended model fell over"),
        "exit" => std::process::exit(3),
        other => panic!("a picture the pretended model does not know: {other}"),
    };
    Some(vec![level as u8; width * height])
}

/// Not a test of anything: the worker the tests below start.
#[test]
fn is_the_worker_when_these_tests_start_it() {
    let Ok(role) = std::env::var(ROLE) else { return };
    let (idle, late) = role.split_once(':').unwrap_or((&role, "0"));
    let millis = |text: &str| text.parse::<u64>().ok().filter(|ms| *ms > 0).map(Duration::from_millis);
    let ended = match millis(late) {
        None => image_worker::work(millis(idle), pretend),
        Some(wait) => image_worker::serve(Late { input: std::io::stdin(), wait: Some(wait) }, std::io::stdout().lock(), millis(idle), pretend),
    };
    std::process::exit(i32::from(ended.is_err()));
}

/// From now on, on this thread, a request starts a worker of the tests that ends after
/// `idle` milliseconds without a request (0: never).
fn workers_idle_after(idle: u64) {
    WORKER_OF_TESTS.set(Some(vec![(ROLE, idle.to_string())]));
}

/// As [`workers_idle_after`], with workers that read their first request only after
/// `late` milliseconds.
fn workers_idle_and_late(idle: u64, late: u64) {
    WORKER_OF_TESTS.set(Some(vec![(ROLE, format!("{idle}:{late}"))]));
}

fn started() -> u64 {
    STATE.with_borrow(|state| state.started)
}

fn running() -> Option<u32> {
    STATE.with_borrow(|state| state.child.as_ref().and_then(|child| child.pid))
}

fn picture(text: &'static str) -> Bytes {
    Bytes::from_static(text.as_bytes())
}

fn logged(level: Level) -> Vec<String> {
    logger::captured().into_iter().filter(|(at, _)| *at == level).map(|(_, message)| message).collect()
}

/// Wait, on the real clock, until the worker that runs is no more.
async fn worker_gone() {
    for _ in 0..1000 {
        if running().is_none() {
            return;
        }
        rt::sleep(5).await;
    }
    panic!("the worker still runs");
}

const STOPPED_IDLE: &str = "Image worker stopped (idle); it starts again with the next job";

#[test]
fn a_mask_comes_back_from_the_worker_and_one_worker_answers_request_after_request() {
    rt::run(async {
        logger::capture();
        workers_idle_after(0);
        assert_eq!(started(), 0);
        assert_eq!(matte_in_worker(picture("level:200"), 3, 2).await, Some(vec![200; 6]));
        // Asked together, each gets its own answer
        let (first, second, third) =
            (matte_in_worker(picture("level:1"), 1, 1), matte_in_worker(picture("sleep:20:2"), 2, 1), matte_in_worker(picture("level:3"), 1, 3));
        assert_eq!((third.await, first.await, second.await), (Some(vec![3; 3]), Some(vec![1]), Some(vec![2; 2])));
        // No mask is an answer, and what the model logged is in the service's log
        assert_eq!(matte_in_worker(picture("none"), 4, 4).await, None);
        assert_eq!(logger::captured(), [(Level::Warn, "Background model failed: pretended".to_owned())]);
        // A model that falls over is named, and the worker goes on
        assert_eq!(matte_in_worker(picture("panic"), 4, 4).await, None);
        assert_eq!(logger::captured(), [(Level::Warn, "Image worker: the pretended model fell over".to_owned())]);
        assert_eq!(matte_in_worker(picture("level:0"), 2, 2).await, Some(vec![0; 4]));
        assert_eq!(started(), 1);
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn a_picture_goes_to_the_worker_as_it_is_whatever_its_bytes_and_however_many() {
    rt::run(async {
        workers_idle_after(0);
        // Three megabytes of every byte there is, the greeting of the worker among them
        let mut image = b"echo".to_vec();
        image.extend(HELLO);
        let mut seed = 7u32;
        image.extend(
            std::iter::repeat_with(|| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .take(3 << 20),
        );
        let image = Bytes::from(image);
        assert_eq!(matte_in_worker(image.clone(), 1, 1).await.as_deref(), Some(&image[..]));
        assert_eq!(matte_in_worker(Bytes::from_static(b"echo"), 0, 0).await, Some(b"echo".to_vec()));
        assert_eq!(started(), 1);
    });
}

#[test]
fn the_worker_runs_at_the_lowest_priority() {
    rt::run(async {
        logger::capture();
        workers_idle_after(0);
        assert_eq!(matte_in_worker(picture("priority"), 1, 1).await, Some(vec![19]));
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn a_worker_killed_at_its_work_owes_no_mask_and_the_next_request_starts_another() {
    rt::run(async {
        logger::capture();
        workers_idle_after(0);
        assert_eq!(matte_in_worker(picture("level:1"), 1, 1).await, Some(vec![1]));
        let (at_work, waiting) = (matte_in_worker(picture("sleep:60000:2"), 1, 1), matte_in_worker(picture("level:3"), 1, 1));
        // Long enough for the worker to have begun
        rt::sleep(50).await;
        let pid = Pid::from_raw(i32::try_from(running().expect("a worker")).unwrap()).unwrap();
        rustix::process::kill_process(pid, Signal::KILL).unwrap();
        assert_eq!((at_work.await, waiting.await), (None, None));
        assert_eq!(logger::captured(), [(Level::Warn, "Image worker exited (SIGKILL); it restarts on the next job".to_owned())]);
        assert_eq!(running(), None);
        assert_eq!(matte_in_worker(picture("level:4"), 2, 1).await, Some(vec![4; 2]));
        assert_eq!(started(), 2);
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn a_worker_that_ends_by_itself_at_its_work_is_named_with_its_code() {
    rt::run(async {
        logger::capture();
        workers_idle_after(0);
        assert_eq!(matte_in_worker(picture("exit"), 1, 1).await, None);
        assert_eq!(logger::captured(), [(Level::Warn, "Image worker exited (3); it restarts on the next job".to_owned())]);
        assert_eq!(matte_in_worker(picture("level:5"), 1, 1).await, Some(vec![5]));
        assert_eq!(started(), 2);
    });
}

#[test]
fn stopping_the_worker_answers_what_it_owed_and_leaves_its_successors_requests_alone() {
    rt::run(async {
        logger::capture();
        // Nothing runs: nothing to stop
        stop_image_worker();
        workers_idle_after(0);
        assert_eq!(matte_in_worker(picture("level:1"), 1, 1).await, Some(vec![1]));
        let owed = matte_in_worker(picture("sleep:60000:2"), 1, 1);
        stop_image_worker();
        assert_eq!(running(), None);
        // Asked before the stopped worker is seen to have ended: of the next one
        let next = matte_in_worker(picture("level:8"), 1, 1);
        assert_eq!(owed.await, None);
        assert_eq!(logger::captured(), [(Level::Warn, "Image worker exited (SIGTERM); it restarts on the next job".to_owned())]);
        assert_eq!(next.await, Some(vec![8]));
        assert_eq!(started(), 2);
        stop_image_worker();
        worker_gone().await;
        stop_image_worker();
        assert_eq!(started(), 2);
    });
}

#[test]
fn an_idle_worker_ends_by_itself_and_the_next_request_starts_another() {
    rt::run(async {
        logger::capture();
        workers_idle_after(120);
        assert_eq!(matte_in_worker(picture("level:1"), 1, 1).await, Some(vec![1]));
        assert_eq!(matte_in_worker(picture("level:2"), 1, 1).await, Some(vec![2]));
        assert_eq!(started(), 1);
        assert!(running().is_some());
        worker_gone().await;
        // It said goodbye: nothing is wrong, and nothing was owed
        assert_eq!(logger::captured(), [(Level::Info, STOPPED_IDLE.to_owned())]);
        assert_eq!(matte_in_worker(picture("level:3"), 2, 2).await, Some(vec![3; 4]));
        assert_eq!(started(), 2);
    });
}

#[test]
fn a_request_that_crosses_the_goodbye_of_an_idle_worker_is_asked_of_the_next_worker() {
    rt::run(async {
        logger::capture();
        // The first worker ends, idle, with the requests still in its pipe: it reads too late
        workers_idle_and_late(100, 60_000);
        let crossing = [matte_in_worker(picture("level:42"), 2, 1), matte_in_worker(picture("level:43"), 1, 1), matte_in_worker(picture("none"), 1, 1)];
        assert_eq!(started(), 1);
        // Those after it read at once
        workers_idle_after(0);
        let [first, second, third] = crossing;
        assert_eq!((first.await, second.await, third.await), (Some(vec![42; 2]), Some(vec![43]), None));
        assert_eq!(started(), 2);
        // No worker died: one stopped and one answered, the model's own line with it
        assert_eq!(logger::captured(), [(Level::Info, STOPPED_IDLE.to_owned()), (Level::Warn, "Background model failed: pretended".to_owned())]);
        // The next worker has the requests in the order they were asked in, before any newer one
        assert_eq!(matte_in_worker(picture("level:44"), 1, 1).await, Some(vec![44]));
        assert_eq!(started(), 2);
    });
}

#[test]
fn a_request_is_given_up_when_worker_after_worker_ends_as_it_arrives() {
    rt::run(async {
        logger::capture();
        workers_idle_and_late(40, 60_000);
        assert_eq!(matte_in_worker(picture("level:1"), 1, 1).await, None);
        assert_eq!(started(), 3);
        assert_eq!(logged(Level::Warn), ["Image worker: 3 workers in a row stopped as a request reached them; it is given up"]);
        // The next request is a new one
        workers_idle_after(0);
        assert_eq!(matte_in_worker(picture("level:2"), 1, 1).await, Some(vec![2]));
        assert_eq!(started(), 4);
    });
}

#[test]
fn a_request_that_cannot_be_sent_has_no_mask() {
    rt::run(async {
        logger::capture();
        // No worker can be started (here: a test that did not say which)
        assert_eq!(matte_in_worker(picture("level:1"), 1, 1).await, None);
        let warned = logged(Level::Warn);
        assert_eq!(warned.len(), 1);
        assert!(warned[0].starts_with("Image worker failed: a test asked the image worker"), "{warned:?}");
        assert_eq!(started(), 0);
        // A size no mask has
        workers_idle_after(0);
        assert_eq!(matte_in_worker(picture("level:1"), usize::MAX, 1).await, None);
        assert_eq!(started(), 0);
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn what_is_read_from_a_worker_ends_with_its_goodbye_or_with_what_is_no_answer() {
    rt::run(async {
        logger::capture();
        let said = |frames: &[&[u8]]| {
            let mut said = b"\nrunning 1 test\n".to_vec();
            said.extend(HELLO);
            for frame in frames {
                said.extend(u32::try_from(frame.len()).unwrap().to_le_bytes());
                said.extend(*frame);
            }
            said
        };
        // Goodbye, and nothing after it is read
        assert!(answers(&mut &said(&[&[3, 2, b'h', b'i'], &[4], &[9, 9]])[..]).await);
        assert_eq!(logger::captured(), [(Level::Info, "hi".to_owned())]);
        // The end without a goodbye; every level of the log on the way
        assert!(!answers(&mut &said(&[&[3, 0, b'e'], &[3, 1, b'w'], &[3, 3, b'd'], &[1, 5, 0, 0, 0, 0, 0, 0, 0, 77]])[..]).await);
        assert_eq!(logger::captured(), [(Level::Error, "e".to_owned()), (Level::Warn, "w".to_owned()), (Level::Debug, "d".to_owned())]);
        // What is no answer, a frame cut off, a frame too long, no greeting at all
        assert!(!answers(&mut &said(&[&[7]])[..]).await);
        let cut = said(&[&[2, 1, 0, 0, 0, 0, 0, 0, 0, b'x']]);
        assert!(!answers(&mut &cut[..cut.len() - 1]).await);
        let mut too_long = said(&[]);
        too_long.extend(u32::MAX.to_le_bytes());
        assert!(!answers(&mut &too_long[..]).await);
        assert!(!answers(&mut &b"usage: something else\n"[..]).await);
        let mut chatter = vec![b'.'; MAX_PREAMBLE];
        chatter.extend(said(&[&[4]]));
        assert!(!answers(&mut &chatter[..]).await);
        assert_eq!(logger::captured(), []);
    });
}

#[test]
fn a_stand_in_answers_for_the_worker_and_for_the_repair_of_glass() {
    rt::run(async {
        logger::capture();
        stand_in(|ask| async move {
            match ask {
                Ask::Matte { image, width, height } => Some(vec![image[0]; width * height]),
                Ask::Seal { mask, width, height, rgba } => (rgba.len() == width * height * 4).then(|| mask.iter().map(|level| 255 - level).collect()),
            }
        });
        assert_eq!(matte_in_worker(picture("abc"), 2, 2).await, Some(vec![b'a'; 4]));
        assert_eq!(seal_in_worker(Bytes::from_static(&[0, 255]), 2, 1, Bytes::from_static(&[9; 8])).await, Some(vec![255, 0]));
        assert_eq!(seal_in_worker(Bytes::from_static(&[0, 255]), 2, 1, Bytes::new()).await, None);
        assert_eq!(started(), 0);
        no_stand_in();
        assert_eq!(matte_in_worker(picture("abc"), 2, 2).await, None);
        assert_eq!(logged(Level::Warn).len(), 1);
    });
}

#[test]
fn glass_is_repaired_here_as_seal_glass_repairs_it() {
    rt::run(async {
        logger::capture();
        // A body of clear glass under a gold cap, with a window in it that the model left out
        const SIZE: usize = 240;
        let (mut rgba, mut mask) = (vec![255u8; SIZE * SIZE * 4], vec![0u8; SIZE * SIZE]);
        let mut paint = |x0: usize, y0: usize, x1: usize, y1: usize, colour: &dyn Fn(usize) -> [u8; 3], alpha: u8| {
            for y in y0..y1 {
                for x in x0..x1 {
                    rgba[(y * SIZE + x) * 4..][..3].copy_from_slice(&colour(x));
                    mask[y * SIZE + x] = alpha;
                }
            }
        };
        paint(100, 10, 140, 40, &|_| [190, 150, 100], 255);
        paint(60, 40, 180, 220, &|_| [240; 3], 255);
        paint(100, 100, 140, 140, &|x| [(249.0 - (x % 40) as f64 * 0.6) as u8; 3], 0);
        let sealed = glass_seal::seal_glass(&mask, SIZE, SIZE, &rgba).into_owned();
        assert_eq!((mask[120 * SIZE + 120], sealed[120 * SIZE + 120]), (0, 255));
        let (mask, rgba) = (Bytes::from(mask), Bytes::from(rgba));
        assert_eq!(seal_in_worker(mask.clone(), SIZE, SIZE, rgba.clone()).await, Some(sealed));
        // A mask that is not the photo's is handed back as it is
        assert_eq!(seal_in_worker(mask.slice(..100), SIZE, SIZE, rgba).await, Some(mask[..100].to_vec()));
        // No worker is started for it
        assert_eq!(started(), 0);
        assert_eq!(logger::captured(), []);
    });
}
