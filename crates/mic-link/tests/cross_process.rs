//! The app and the microphone effect live in different processes. This test plays the
//! effect, and starts a second copy of itself to play the app, so audio, the mute flag
//! and the heartbeat cross a real process boundary through a real shared section.
//!
//! The link is `Local\` rather than the installed effect's `Global\`, because creating
//! a global name needs a right only services hold.

#![cfg(windows)]

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use mic_link::{LatencyWindow, LinkFormat, LinkMemory, LinkReader, LinkWriter, SharedLink};

/// Set in the child process: the name of the link to write to.
const WRITER_LINK_ENV: &str = "SOUNDMIXIR_TEST_WRITER_LINK";
const FORMAT: LinkFormat = LinkFormat {
    sample_rate: 48_000,
    channels: 1,
};
/// One 10 ms buffer.
const CHUNK_FRAMES: usize = 480;
const CHUNKS: usize = 200;
const TOTAL_FRAMES: usize = CHUNK_FRAMES * CHUNKS;

/// The app's side, run only in the child process (a no-op in a normal test run).
/// Writes frames numbered 1, 2, 3, ... so the effect side can check their order,
/// keeps the microphone muted while it streams, and unmutes before it exits.
#[test]
fn helper_writer_process() {
    let Ok(link_name) = std::env::var(WRITER_LINK_ENV) else {
        return;
    };
    let link = SharedLink::open(&link_name).expect("the effect created the link");
    let format = link
        .layout()
        .microphone_format()
        .expect("the effect published its format");
    let writer = LinkWriter::start(&link, format);
    for chunk in 0..CHUNKS {
        let first = chunk * CHUNK_FRAMES + 1;
        let samples: Vec<f32> = (first..first + CHUNK_FRAMES)
            .map(|number| number as f32)
            .collect();
        writer.write(&link, &samples);
        writer.set_microphone_muted(&link, true);
        std::thread::sleep(Duration::from_millis(2));
    }
    writer.set_microphone_muted(&link, false);
}

fn spawn_writer(link_name: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_writer_process", "--nocapture"])
        .env(WRITER_LINK_ENV, link_name)
        .spawn()
        .expect("the writer process starts")
}

/// What the effect side heard, one entry per buffer that received audio.
struct Received {
    buffers: Vec<Vec<f32>>,
    saw_mute: bool,
}

fn listen_until_exit(link: &SharedLink, writer: &mut Child) -> Received {
    let mut reader = LinkReader::new(LatencyWindow::from_milliseconds(48_000, 20, 100));
    let mut received = Received {
        buffers: Vec::new(),
        saw_mute: false,
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    while writer.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the writer process hung");
        let mut buffer = [0.0_f32; CHUNK_FRAMES];
        let frames = reader.mix_into(link, &mut buffer, FORMAT);
        if frames > 0 {
            received.buffers.push(buffer[..frames].to_vec());
        }
        received.saw_mute |= link.layout().is_microphone_muted();
        std::thread::yield_now();
    }
    received
}

#[test]
fn audio_and_mute_cross_from_the_app_process_to_the_effect() {
    let link_name = format!(r"Local\SoundMixirCrossProcessTest-{}", std::process::id());
    let effect_side = SharedLink::create(&link_name).unwrap();
    effect_side.layout().publish_microphone_format(FORMAT);

    let mut writer = spawn_writer(&link_name);
    let received = listen_until_exit(&effect_side, &mut writer);
    assert!(
        writer.wait().unwrap().success(),
        "the writer process failed"
    );

    for buffer in &received.buffers {
        assert!(
            buffer.windows(2).all(|pair| pair[1] == pair[0] + 1.0),
            "a buffer's frames arrived out of order or torn: {buffer:?}"
        );
    }
    let firsts_and_lasts: Vec<(f32, f32)> = received
        .buffers
        .iter()
        .map(|buffer| (buffer[0], buffer[buffer.len() - 1]))
        .collect();
    assert!(
        firsts_and_lasts
            .windows(2)
            .all(|pair| pair[1].0 > pair[0].1),
        "audio went backwards between buffers"
    );
    let frames_heard: usize = received.buffers.iter().map(Vec::len).sum();
    assert!(
        frames_heard >= TOTAL_FRAMES / 2,
        "heard only {frames_heard} of {TOTAL_FRAMES} frames"
    );

    assert!(received.saw_mute, "the mute never reached the effect");
    assert!(
        !effect_side.layout().is_microphone_muted(),
        "the app left the microphone muted"
    );
    assert_eq!(effect_side.layout().writer_heartbeat(), CHUNKS as u64 + 1);
}
