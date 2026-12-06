//! Tests of the worker's side of the pipe: the frames, and the loop that answers requests,
//! run here on pipes held in memory. The TypeScript has no tests of its worker; the worker
//! as a process of its own is tested from the service's side (image_worker_client_test.rs).

use std::io::{self, Cursor, Read};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use super::*;

/// Requests as the service writes them, one after the other.
fn requests(list: &[(u64, u32, u32, &[u8])]) -> Vec<u8> {
    let mut written = Vec::new();
    for (rid, width, height, image) in list {
        written.extend(request_head(*rid, *width, *height, image.len()).expect("a request that fits a frame"));
        written.extend(*image);
    }
    written
}

/// What a worker wrote, taken apart: its greeting, then its answers.
fn replies(mut written: &[u8]) -> Vec<Reply> {
    let mut hello = [0; HELLO.len()];
    written.read_exact(&mut hello).expect("a greeting");
    assert_eq!(&hello, HELLO);
    let mut replies = Vec::new();
    while let Some(frame) = read_frame(&mut written).expect("whole frames") {
        replies.push(reply_of(frame).expect("an answer"));
    }
    replies
}

/// The mask of the tests: the picture's first byte all over, no mask for the picture
/// "none" (with a line in the log), and a panic for the picture "panic".
fn pretend(image: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    match image {
        b"none" => {
            logger::warn("Background model failed: pretended");
            None
        }
        b"panic" => panic!("the pretended model fell over"),
        _ => Some(vec![image.first().copied().unwrap_or(0); width * height]),
    }
}

/// A pipe a test writes into piece by piece, and closes by dropping its end.
struct Pipe {
    pieces: Receiver<Vec<u8>>,
    piece: Cursor<Vec<u8>>,
}

fn pipe() -> (Sender<Vec<u8>>, Pipe) {
    let (write, pieces) = mpsc::channel();
    (write, Pipe { pieces, piece: Cursor::new(Vec::new()) })
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let read = self.piece.read(buffer)?;
            if read > 0 || buffer.is_empty() {
                return Ok(read);
            }
            match self.pieces.recv() {
                Ok(piece) => self.piece = Cursor::new(piece),
                Err(_) => return Ok(0),
            }
        }
    }
}

#[test]
fn a_request_and_every_answer_come_out_of_their_frames_as_they_went_in() {
    let image: Vec<u8> = (0..=255).cycle().take(1000).collect();
    let written = requests(&[(0x0102_0304_0506_0708, 640, 480, &image)]);
    // length, id, width and height, little end first, then the picture as it is
    assert_eq!(written[..4], 1016u32.to_le_bytes());
    assert_eq!(written[4..12], [8, 7, 6, 5, 4, 3, 2, 1]);
    assert_eq!(written[12..20], [0x80, 2, 0, 0, 0xe0, 1, 0, 0]);
    assert_eq!(written[20..], image[..]);
    let frame = read_frame(&mut &written[..]).unwrap().unwrap();
    assert_eq!(request_of(frame), Some(Request { rid: 0x0102_0304_0506_0708, width: 640, height: 480, image }));
    assert_eq!(request_of(requests(&[(1, 2, 3, b"")])[4..].to_vec()), Some(Request { rid: 1, width: 2, height: 3, image: Vec::new() }));

    let answers = [
        Reply::Mask { rid: u64::MAX, mask: vec![0, 10, 13, 255] },
        Reply::Mask { rid: 2, mask: Vec::new() },
        Reply::NoMask { rid: 3, error: String::new() },
        Reply::NoMask { rid: 4, error: "the model fell over: à la carte".to_owned() },
        Reply::Log { level: Level::Error, message: "one".to_owned() },
        Reply::Log { level: Level::Warn, message: "two".to_owned() },
        Reply::Log { level: Level::Info, message: "three\nlines".to_owned() },
        Reply::Log { level: Level::Debug, message: String::new() },
        Reply::Bye,
    ];
    let mut written = HELLO.to_vec();
    for answer in &answers {
        write_reply(&mut written, answer).unwrap();
    }
    assert_eq!(replies(&written), answers);
    // a mask: length, kind 1, the id, the mask
    assert_eq!(written[8..25], [13, 0, 0, 0, 1, 255, 255, 255, 255, 255, 255, 255, 255, 0, 10, 13, 255]);
    // goodbye: length 1, kind 4
    assert_eq!(written[written.len() - 5..], [1, 0, 0, 0, 4]);
}

#[test]
fn what_is_no_request_and_no_answer_is_none() {
    assert_eq!(request_of(vec![0; 15]), None);
    assert_eq!(request_of(Vec::new()), None);
    for frame in [vec![], vec![0], vec![5], vec![1, 0, 0, 0, 0, 0, 0, 0], vec![2], vec![3], vec![3, 4, b'x'], vec![4, 0]] {
        assert_eq!(reply_of(frame.clone()), None, "{frame:?}");
    }
    // A picture too large for a frame is not sent
    assert!(request_head(1, 1, 1, MAX_FRAME - 16).is_some());
    assert_eq!(request_head(1, 1, 1, MAX_FRAME - 15), None);
    assert_eq!(request_head(1, 1, 1, usize::MAX), None);
    let mut written = Vec::new();
    assert_eq!(write_reply(&mut written, &Reply::Mask { rid: 1, mask: vec![0; MAX_FRAME] }).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(written.is_empty());
}

#[test]
fn answers_each_request_in_turn_and_ends_when_the_service_closes_the_pipe() {
    logger::capture();
    let input = requests(&[(1, 3, 2, b"a"), (2, 1, 1, b"none"), (3, 1, 1, b"panic"), (9, 2, 2, b"\0"), (4, 0, 7, b"z")]);
    let mut output = Vec::new();
    serve(Cursor::new(input), &mut output, Some(Duration::from_secs(3600)), pretend).unwrap();
    assert_eq!(
        replies(&output),
        [
            Reply::Mask { rid: 1, mask: vec![b'a'; 6] },
            // What the model logged goes before its answer
            Reply::Log { level: Level::Warn, message: "Background model failed: pretended".to_owned() },
            Reply::NoMask { rid: 2, error: String::new() },
            // A model that falls over is an answer too, and the worker goes on
            Reply::NoMask { rid: 3, error: "the pretended model fell over".to_owned() },
            Reply::Mask { rid: 9, mask: vec![0; 4] },
            Reply::Mask { rid: 4, mask: Vec::new() },
        ]
    );
    // No goodbye: the service closed the pipe, it waits for nothing
    assert_eq!(logger::captured(), []);
}

#[test]
fn says_what_was_logged_before_the_first_request_too() {
    logger::capture();
    logger::warn("Could not lower image worker priority: pretended");
    let mut output = Vec::new();
    serve(Cursor::new(Vec::new()), &mut output, None, pretend).unwrap();
    assert_eq!(replies(&output), [Reply::Log { level: Level::Warn, message: "Could not lower image worker priority: pretended".to_owned() }]);
}

#[test]
fn says_goodbye_and_ends_when_no_request_has_come_for_long_enough() {
    let (_open, input) = pipe();
    let mut output = Vec::new();
    let began = Instant::now();
    serve(input, &mut output, Some(Duration::from_millis(40)), pretend).unwrap();
    assert!(began.elapsed() >= Duration::from_millis(40));
    assert_eq!(replies(&output), [Reply::Bye]);
}

#[test]
fn counts_the_idle_time_from_its_last_answer_and_loses_no_request_that_waited_for_one() {
    let (write, input) = pipe();
    // Both are there before the first is begun, and each takes longer than the idle time
    write.send(requests(&[(1, 1, 1, b"a"), (2, 1, 1, b"b")])).unwrap();
    let mut output = Vec::new();
    let began = Instant::now();
    let slow = |image: &[u8], width: usize, height: usize| {
        std::thread::sleep(Duration::from_millis(60));
        pretend(image, width, height)
    };
    serve(input, &mut output, Some(Duration::from_millis(30)), slow).unwrap();
    assert!(began.elapsed() >= Duration::from_millis(150));
    assert_eq!(replies(&output), [Reply::Mask { rid: 1, mask: vec![b'a'] }, Reply::Mask { rid: 2, mask: vec![b'b'] }, Reply::Bye]);
    // What comes after the goodbye is never read: the service asks the next worker
    drop(write.send(requests(&[(3, 1, 1, b"c")])));
}

#[test]
fn never_ends_by_itself_when_it_has_no_idle_time() {
    let (write, input) = pipe();
    let (written, output) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let mut answers = Vec::new();
        let ended = serve(input, &mut answers, None, pretend);
        written.send(answers).unwrap();
        ended
    });
    assert_eq!(output.recv_timeout(Duration::from_millis(80)), Err(mpsc::RecvTimeoutError::Timeout));
    write.send(requests(&[(7, 1, 2, b"q")])).unwrap();
    assert_eq!(output.recv_timeout(Duration::from_millis(80)), Err(mpsc::RecvTimeoutError::Timeout));
    drop(write);
    assert_eq!(replies(&output.recv().unwrap()), [Reply::Mask { rid: 7, mask: vec![b'q'; 2] }]);
    worker.join().unwrap().unwrap();
}

#[test]
fn ends_with_an_error_on_a_request_it_cannot_read() {
    let ended = |input: Vec<u8>| {
        let mut output = Vec::new();
        let ended = serve(Cursor::new(input), &mut output, None, pretend).map_err(|err| (err.kind(), err.to_string()));
        (ended, replies(&output))
    };
    // shorter than a request's head
    assert_eq!(ended(vec![3, 0, 0, 0, 1, 2, 3]), (Err((io::ErrorKind::InvalidData, "a request too short".to_owned())), vec![]));
    // longer than any frame
    let too_long = u32::try_from(MAX_FRAME + 1).unwrap().to_le_bytes().to_vec();
    assert_eq!(ended(too_long), (Err((io::ErrorKind::InvalidData, format!("a frame of {} bytes", MAX_FRAME + 1))), vec![]));
    // cut off in its length, and in its picture: the one before it is answered
    let mut cut = requests(&[(1, 1, 1, b"a"), (2, 1, 1, b"abcdef")]);
    cut.truncate(cut.len() - 2);
    assert_eq!(ended(cut.clone()).0.unwrap_err().0, io::ErrorKind::UnexpectedEof);
    assert_eq!(ended(cut).1, [Reply::Mask { rid: 1, mask: vec![b'a'] }]);
    assert_eq!(ended(vec![9, 0]).0.unwrap_err().0, io::ErrorKind::UnexpectedEof);
}

#[test]
fn is_started_with_its_settings_as_arguments_and_reads_them_back() {
    let settings = BackgroundModel { name: "isnet".to_owned(), directory: "/app/models".to_owned(), threads: 3, idle_seconds: 120 };
    let arguments = arguments_of(&settings);
    assert_eq!(arguments, ["image-worker", "isnet", "/app/models", "3", "120"]);
    assert_eq!(arguments[0], COMMAND);
    assert_eq!(settings_of(&arguments[1..]), Some(settings.clone()));
    let never = BackgroundModel { name: String::new(), directory: "models of mine".to_owned(), threads: 1, idle_seconds: 0 };
    assert_eq!(settings_of(&arguments_of(&never)[1..]), Some(never));

    let with = |at: usize, value: &str| {
        let mut arguments = arguments[1..].to_vec();
        arguments[at] = value.to_owned();
        settings_of(&arguments)
    };
    assert_eq!(with(2, "0"), None);
    assert_eq!(with(2, "many"), None);
    assert_eq!(with(3, "-1"), None);
    assert_eq!(with(3, ""), None);
    assert_eq!(settings_of(&arguments[1..4]), None);
    assert_eq!(settings_of(&arguments), None);
    assert_eq!(settings_of(&[]), None);
}
