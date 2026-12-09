//! Catches the stream of a server whose player is built in JavaScript (Server 2), the way the
//! Android app does with its WebView: the embed page loads in a hidden WebView2 view, and the
//! first playlist or video it requests (from any frame) is handed to libmpv with the request's
//! headers. Ads and pop-ups are blocked by Vortex Shield while it loads.
//!
//! Extraction runs on worker threads, but a WebView lives on the UI thread, so workers queue a
//! job with [`sniff`] and wait; [`Sniffer::pump`], called every frame, runs the jobs.

use std::{
    sync::{Mutex, OnceLock, mpsc},
    time::Duration,
};

#[cfg(target_os = "windows")]
mod shield;
#[cfg(target_os = "windows")]
mod windows;

/// A stream the page asked for, with the headers it sent and any subtitle URLs it loaded.
#[derive(Clone, Debug)]
pub struct Captured {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub subtitles: Vec<String>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
struct Job {
    embed_url: String,
    timeout: Duration,
    reply: mpsc::Sender<Option<Captured>>,
}

static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static CONTEXT: OnceLock<eframe::egui::Context> = OnceLock::new();

/// Whether this platform can catch streams this way.
pub const SUPPORTED: bool = cfg!(target_os = "windows");

/// Opens `embed_url` in the hidden view and returns the stream it requests, or `None` after
/// `timeout`. Blocks; call it from a worker thread.
pub fn sniff(embed_url: &str, timeout: Duration) -> Option<Captured> {
    if !SUPPORTED {
        return None;
    }
    let ctx = CONTEXT.get()?;
    let (reply, result) = mpsc::channel();
    QUEUE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push(Job {
            embed_url: embed_url.to_owned(),
            timeout,
            reply,
        });
    ctx.request_repaint();
    // The UI thread may be busy with a job before this one.
    result
        .recv_timeout(timeout * 3 + Duration::from_secs(5))
        .ok()
        .flatten()
}

/// Whether a request is for something to play: a playlist, a manifest or a video file.
pub fn is_stream_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http") {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    // A demo manifest bundled with some players, not the film.
    if lower.contains("dash.akamaized.net/akamai/bbb") {
        return false;
    }
    path.ends_with(".m3u8")
        || path.ends_with(".mpd")
        || path.ends_with("/master.txt")
        || path.ends_with("/playlist.txt")
        || path.ends_with(".mp4")
        || path.ends_with(".mkv")
        || path.ends_with(".webm")
        || lower.contains(".m3u8?")
}

/// Whether a request is an external subtitle file.
pub fn is_subtitle_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http") {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    path.ends_with(".vtt") || path.ends_with(".srt") || path.ends_with(".ass")
}

/// How good a capture is: master playlists beat variant playlists, which beat files.
pub fn rank(url: &str) -> u8 {
    let lower = url.to_ascii_lowercase();
    if lower.contains("master") {
        0
    } else if lower.contains(".m3u8") || lower.contains(".mpd") || lower.contains("playlist") {
        1
    } else {
        2
    }
}

/// Debug builds only: `VORTEX_DEBUG_SNIFF=<embed url>` catches that page's stream once and
/// prints it, timing included.
#[cfg(debug_assertions)]
pub fn debug_sniff() {
    let Some(url) = std::env::var("VORTEX_DEBUG_SNIFF")
        .ok()
        .filter(|url| !url.is_empty())
    else {
        return;
    };
    // SAFETY: read once, on the UI thread.
    unsafe { std::env::remove_var("VORTEX_DEBUG_SNIFF") };
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let result = sniff(&url, Duration::from_secs(20));
        eprintln!(
            "[sniff] {:.1}s {}",
            started.elapsed().as_secs_f32(),
            match result {
                Some(captured) => format!("{} {:?}", captured.url, captured.headers),
                None => "nothing".to_owned(),
            }
        );
    });
}

/// Runs the queued jobs; lives with the app on the UI thread.
#[derive(Default)]
pub struct Sniffer {
    #[cfg(target_os = "windows")]
    active: Option<windows::Active>,
}

impl Sniffer {
    pub fn pump(&mut self, frame: &eframe::Frame, ctx: &eframe::egui::Context) {
        let _ = CONTEXT.set(ctx.clone());
        #[cfg(target_os = "windows")]
        {
            if let Some(active) = &mut self.active {
                if !active.poll(ctx) {
                    return;
                }
                self.active = None;
            }
            let job = {
                let mut queue = QUEUE.lock().unwrap_or_else(|poison| poison.into_inner());
                if queue.is_empty() {
                    return;
                }
                queue.remove(0)
            };
            match windows::Active::start(job, frame, ctx) {
                Ok(active) => self.active = active,
                Err(job) => {
                    // The runtime isn't ready yet: try again on a later frame.
                    QUEUE
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .insert(0, job);
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = frame;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_streams_and_prefers_master_playlists() {
        assert!(is_stream_url("https://cdn.example/x/master.m3u8?token=1"));
        assert!(is_stream_url("https://cdn.example/x/index.m3u8"));
        assert!(is_stream_url("https://cdn.example/play/master.txt"));
        assert!(is_stream_url("https://cdn.example/film.mp4"));
        assert!(!is_stream_url("https://cdn.example/seg-001.ts"));
        assert!(!is_stream_url(
            "https://nxsha.space/_next/static/chunks/a.js"
        ));
        assert!(!is_stream_url(
            "https://dash.akamaized.net/akamai/bbb_30fps/bbb_30fps.mpd"
        ));
        assert!(rank("https://a/master.m3u8") < rank("https://a/720p.m3u8"));
        assert!(rank("https://a/720p.m3u8") < rank("https://a/film.mp4"));
        assert!(is_subtitle_url("https://subs.example/en.vtt?v=1"));
        assert!(is_subtitle_url("https://subs.example/en.SRT"));
        assert!(!is_subtitle_url("https://cdn.example/master.m3u8"));
    }
}
