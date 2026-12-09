// SPDX-License-Identifier: GPL-3.0-only
//! Downloads, as the Vortex app's: a resolved stream saved to disk for watching offline.
//!
//! HLS streams are saved the way the app saves them: the best video variant (and its separate
//! audio rendition, when the stream keeps audio apart) is fetched segment by segment, each
//! into its own file, decrypting AES-128 and dropping the junk some hosts put in front of
//! segments. A paused download resumes from the last finished segment. Where the app then
//! remuxes the segments into one MP4, the desktop writes local playlists next to them, which
//! libmpv plays with full seeking. Plain video files are fetched with resumable range requests.

use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;

/// Downloads running at once; the rest wait their turn.
const PARALLEL: usize = 2;
const INDEX: &str = "downloads.json";
const ATTEMPTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Queued,
    Resolving,
    Downloading,
    Paused,
    Failed(String),
    Done,
}

/// A subtitle the stream offers, as saved with the download.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleRef {
    pub url: String,
    pub language: String,
    pub label: String,
}

/// One download: what it is, where its stream comes from and how far it got.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub title: Title,
    pub season: u32,
    pub episode: u32,
    #[serde(default)]
    pub episode_name: Option<String>,
    #[serde(default)]
    pub still: Option<String>,
    /// The resolved stream; empty until a stream is found, and cleared by Retry.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub subtitles: Vec<SubtitleRef>,
    #[serde(default)]
    pub server: String,
    /// Its folder inside the downloads folder.
    pub folder: String,
    pub status: Status,
    #[serde(default)]
    pub done_units: u32,
    #[serde(default)]
    pub total_units: u32,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub created: u64,
    /// The file to play, relative to the folder, once done.
    #[serde(default)]
    pub entry: Option<String>,
    /// Saved subtitles: file (relative to the folder), label and language.
    #[serde(default)]
    pub local_subtitles: Vec<(String, String, String)>,
}

impl Item {
    pub fn is_series(&self) -> bool {
        self.title.is_series()
    }

    pub fn fraction(&self) -> f32 {
        if self.total_units == 0 {
            0.0
        } else {
            (self.done_units as f32 / self.total_units as f32).clamp(0.0, 1.0)
        }
    }

    pub fn active(&self) -> bool {
        matches!(
            self.status,
            Status::Queued | Status::Resolving | Status::Downloading
        )
    }
}

/// "movie-550-1-1", one per movie or episode.
pub fn item_id(title: &Title, season: u32, episode: u32) -> String {
    let (season, episode) = if title.is_series() {
        (season, episode)
    } else {
        (1, 1)
    };
    format!("{}-{}-{season}-{episode}", title.kind().path(), title.id)
}

/// Where downloads go: `VORTEX_DOWNLOADS_DIR`, else the Videos folder (Movies on macOS).
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VORTEX_DOWNLOADS_DIR").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let videos = if cfg!(target_os = "macos") {
        "Movies"
    } else {
        "Videos"
    };
    home.join(videos).join("Vortex Downloads")
}

/// A folder name from the title, safe on every system, ending in the item's id.
fn folder_name(title: &Title, season: u32, episode: u32, id: &str) -> String {
    let mut name: String = title
        .name()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.()'".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    name.truncate(60);
    let name = name.trim_end_matches(['.', ' ']).to_owned();
    if title.is_series() {
        format!("{name} S{season:02}E{episode:02} [{id}]")
    } else {
        format!("{name} [{id}]")
    }
}

enum Event {
    Resolved {
        id: String,
        url: String,
        headers: Vec<(String, String)>,
        subtitles: Vec<SubtitleRef>,
        server: String,
    },
    Progress {
        id: String,
        done: u32,
        total: u32,
        bytes: u64,
    },
    Finished {
        id: String,
        entry: String,
        subtitles: Vec<(String, String, String)>,
        bytes: u64,
    },
    Failed {
        id: String,
        message: String,
    },
    /// The worker stopped because it was paused or the item deleted.
    Stopped {
        id: String,
    },
}

/// Every download, the workers running them and the downloads folder.
pub struct Manager {
    pub items: Vec<Item>,
    dir: PathBuf,
    running: HashMap<String, Arc<AtomicBool>>,
    sender: mpsc::Sender<Event>,
    receiver: mpsc::Receiver<Event>,
    dirty: bool,
    saved_at: Instant,
    /// Recent speed per download: when and how many bytes, and bytes per second.
    speeds: HashMap<String, (Instant, u64, f64)>,
    /// Deleted downloads whose worker is still stopping: their id and folder, removed again
    /// once the worker has stopped writing.
    doomed: Vec<(String, PathBuf)>,
}

impl Manager {
    /// Reads the downloads index; downloads that were running when Vortex closed carry on.
    pub fn load() -> Self {
        Self::at(default_dir())
    }

    /// The downloads kept in `dir`.
    fn at(dir: PathBuf) -> Self {
        let mut items: Vec<Item> = std::fs::read_to_string(dir.join(INDEX))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        for item in &mut items {
            if matches!(item.status, Status::Resolving | Status::Downloading) {
                item.status = Status::Queued;
            }
        }
        let (sender, receiver) = mpsc::channel();
        Self {
            items,
            dir,
            running: HashMap::new(),
            sender,
            receiver,
            dirty: false,
            saved_at: Instant::now(),
            speeds: HashMap::new(),
            doomed: Vec::new(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn get(&self, title: &Title, season: u32, episode: u32) -> Option<&Item> {
        let id = item_id(title, season, episode);
        self.items.iter().find(|item| item.id == id)
    }

    /// The finished download of this movie or episode, with the file to play.
    pub fn playable(&self, title: &Title, season: u32, episode: u32) -> Option<(&Item, PathBuf)> {
        let item = self
            .get(title, season, episode)
            .filter(|item| item.status == Status::Done)?;
        let path = self.dir.join(&item.folder).join(item.entry.as_ref()?);
        path.exists().then_some((item, path))
    }

    pub fn folder(&self, item: &Item) -> PathBuf {
        self.dir.join(&item.folder)
    }

    /// Bytes per second, while downloading.
    pub fn speed(&self, id: &str) -> Option<f64> {
        self.speeds
            .get(id)
            .filter(|(at, _, _)| at.elapsed() < Duration::from_secs(5))
            .map(|(_, _, speed)| *speed)
            .filter(|speed| *speed > 0.0)
    }

    /// Queues a movie or episode; does nothing if it's already there.
    pub fn add(
        &mut self,
        title: &Title,
        season: u32,
        episode: u32,
        episode_name: Option<String>,
        still: Option<String>,
    ) {
        let id = item_id(title, season, episode);
        if self.items.iter().any(|item| item.id == id) {
            return;
        }
        let (season, episode) = if title.is_series() {
            (season, episode)
        } else {
            (1, 1)
        };
        self.items.insert(
            0,
            Item {
                folder: folder_name(title, season, episode, &id),
                id,
                title: title.clone(),
                season,
                episode,
                episode_name,
                still,
                url: String::new(),
                headers: Vec::new(),
                subtitles: Vec::new(),
                server: String::new(),
                status: Status::Queued,
                done_units: 0,
                total_units: 0,
                bytes: 0,
                created: now_ms(),
                entry: None,
                local_subtitles: Vec::new(),
            },
        );
        self.dirty = true;
    }

    pub fn pause(&mut self, id: &str) {
        if let Some(cancel) = self.running.get(id) {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id)
            && item.active()
        {
            item.status = Status::Paused;
            self.dirty = true;
        }
    }

    pub fn resume(&mut self, id: &str) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id)
            && matches!(item.status, Status::Paused | Status::Failed(_))
        {
            item.status = Status::Queued;
            self.dirty = true;
        }
    }

    /// Finds a fresh stream (links expire) and carries on with the segments already saved.
    pub fn retry(&mut self, id: &str) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            item.url.clear();
            item.status = Status::Queued;
            self.dirty = true;
        }
    }

    /// Stops the download and removes its files.
    pub fn delete(&mut self, id: &str) {
        let Some(index) = self.items.iter().position(|item| item.id == id) else {
            return;
        };
        let item = self.items.remove(index);
        let folder = self.dir.join(&item.folder);
        let _ = std::fs::remove_dir_all(&folder);
        if let Some(cancel) = self.running.get(id) {
            cancel.store(true, Ordering::Relaxed);
            // The worker may still be writing; the folder goes again when it stops.
            self.doomed.push((id.to_owned(), folder));
        }
        self.speeds.remove(id);
        self.dirty = true;
    }

    /// Takes in the workers' news, starts queued downloads and saves the index now and then.
    pub fn tick(&mut self, extractor: &Arc<Extractor>, ctx: &Context) {
        while let Ok(event) = self.receiver.try_recv() {
            self.apply(event);
        }
        let running = self.running.len();
        let waiting: Vec<String> = self
            .items
            .iter()
            .rev()
            .filter(|item| item.status == Status::Queued && !self.running.contains_key(&item.id))
            .map(|item| item.id.clone())
            .take(PARALLEL.saturating_sub(running))
            .collect();
        for id in waiting {
            self.start(&id, extractor, ctx);
        }
        if self.dirty && self.saved_at.elapsed() > Duration::from_secs(2) {
            self.save();
        }
        if !self.running.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn apply(&mut self, event: Event) {
        let id = match &event {
            Event::Resolved { id, .. }
            | Event::Progress { id, .. }
            | Event::Finished { id, .. }
            | Event::Failed { id, .. }
            | Event::Stopped { id } => id.clone(),
        };
        if matches!(
            event,
            Event::Finished { .. } | Event::Failed { .. } | Event::Stopped { .. }
        ) {
            self.running.remove(&id);
            if let Some(index) = self.doomed.iter().position(|(doomed, _)| *doomed == id) {
                let (_, folder) = self.doomed.remove(index);
                let _ = std::fs::remove_dir_all(folder);
            }
        }
        let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
            return;
        };
        self.dirty = true;
        match event {
            Event::Resolved {
                url,
                headers,
                subtitles,
                server,
                ..
            } => {
                item.url = url;
                item.headers = headers;
                item.subtitles = subtitles;
                item.server = server;
                if item.status == Status::Resolving {
                    item.status = Status::Downloading;
                }
            }
            Event::Progress {
                done, total, bytes, ..
            } => {
                let now = Instant::now();
                let speed = match self.speeds.get(&id) {
                    Some((at, before, speed)) if bytes >= *before => {
                        let seconds = now.duration_since(*at).as_secs_f64().max(0.05);
                        let current = (bytes - before) as f64 / seconds;
                        if *speed > 0.0 {
                            speed * 0.7 + current * 0.3
                        } else {
                            current
                        }
                    }
                    _ => 0.0,
                };
                self.speeds.insert(id.clone(), (now, bytes, speed));
                item.done_units = done;
                item.total_units = total;
                item.bytes = bytes;
                if item.status == Status::Resolving {
                    item.status = Status::Downloading;
                }
            }
            Event::Finished {
                entry,
                subtitles,
                bytes,
                ..
            } => {
                item.entry = Some(entry);
                item.local_subtitles = subtitles;
                item.bytes = bytes;
                item.done_units = item.total_units.max(1);
                item.total_units = item.total_units.max(1);
                item.status = Status::Done;
                self.speeds.remove(&id);
            }
            Event::Failed { message, .. } => {
                if item.active() {
                    item.status = Status::Failed(message);
                }
                self.speeds.remove(&id);
            }
            Event::Stopped { .. } => {
                if item.active() {
                    item.status = Status::Paused;
                }
                self.speeds.remove(&id);
            }
        }
    }

    fn start(&mut self, id: &str, extractor: &Arc<Extractor>, ctx: &Context) {
        let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
            return;
        };
        item.status = if item.url.is_empty() {
            Status::Resolving
        } else {
            Status::Downloading
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.insert(id.to_owned(), Arc::clone(&cancel));
        let job = Job {
            item: item.clone(),
            folder: self.dir.join(&item.folder),
            cancel,
            sender: self.sender.clone(),
            ctx: ctx.clone(),
        };
        let extractor = Arc::clone(extractor);
        self.dirty = true;
        thread::spawn(move || job.run(&extractor));
    }

    pub fn save(&mut self) {
        self.dirty = false;
        self.saved_at = Instant::now();
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.items) {
            let temporary = self.dir.join(format!("{INDEX}.tmp"));
            if std::fs::write(&temporary, text).is_ok() {
                let _ = std::fs::rename(&temporary, self.dir.join(INDEX));
            }
        }
    }

    /// Stops every worker, as Vortex closes; they carry on next time.
    pub fn shutdown(&mut self) {
        for cancel in self.running.values() {
            cancel.store(true, Ordering::Relaxed);
        }
        let running: Vec<String> = self.running.keys().cloned().collect();
        for item in &mut self.items {
            if running.contains(&item.id) && item.active() {
                item.status = Status::Queued;
            }
        }
        self.save();
    }
}

fn now_ms() -> u64 {
    u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .unwrap_or_default()
}

/// One download running on its own thread.
struct Job {
    item: Item,
    folder: PathBuf,
    cancel: Arc<AtomicBool>,
    sender: mpsc::Sender<Event>,
    ctx: Context,
}

/// Why a worker stopped early.
enum Stop {
    Cancelled,
    Failed(String),
}

impl From<String> for Stop {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl Job {
    fn send(&self, event: Event) {
        let _ = self.sender.send(event);
        self.ctx.request_repaint();
    }

    fn cancelled(&self) -> Result<(), Stop> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    fn run(mut self, extractor: &Arc<Extractor>) {
        let id = self.item.id.clone();
        match self.download(extractor) {
            Ok(()) => {}
            Err(Stop::Cancelled) => self.send(Event::Stopped { id }),
            Err(Stop::Failed(message)) => self.send(Event::Failed { id, message }),
        }
    }

    fn download(&mut self, extractor: &Arc<Extractor>) -> Result<(), Stop> {
        if self.item.url.is_empty() {
            let target = playback_target(&self.item.title, self.item.season, self.item.episode);
            let media = extractor.resolve(target, None, &[])?;
            self.item.url = media.url.clone();
            self.item.headers = media.headers.clone();
            self.item.subtitles = media
                .subtitles
                .iter()
                .map(|subtitle| SubtitleRef {
                    url: subtitle.url.clone(),
                    language: subtitle.language.clone(),
                    label: subtitle.label.clone(),
                })
                .collect();
            self.item.server = media.server.short_label().to_owned();
            self.send(Event::Resolved {
                id: self.item.id.clone(),
                url: self.item.url.clone(),
                headers: self.item.headers.clone(),
                subtitles: self.item.subtitles.clone(),
                server: self.item.server.clone(),
            });
        }
        self.cancelled()?;
        std::fs::create_dir_all(&self.folder)
            .map_err(|error| format!("Couldn't create the download folder: {error}"))?;
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .user_agent(extractor::BROWSER_USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        let fetcher = Fetcher {
            client,
            headers: self.item.headers.clone(),
        };
        let file = extractor::infer_kind(&self.item.url) == Some(extractor::StreamKind::File);
        let (entry, bytes) = if file {
            self.download_file(&fetcher)?
        } else {
            self.download_hls(&fetcher)?
        };
        let subtitles = self.download_subtitles(&fetcher);
        self.send(Event::Finished {
            id: self.item.id.clone(),
            entry,
            subtitles,
            bytes,
        });
        Ok(())
    }

    /// A direct video file, resumed with a range request when part of it is already here.
    fn download_file(&self, fetcher: &Fetcher) -> Result<(String, u64), Stop> {
        use std::io::{Read, Write};
        let extension = Url::parse(&self.item.url)
            .ok()
            .and_then(|url| {
                Path::new(url.path())
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .map(str::to_lowercase)
            })
            .filter(|extension| ["mp4", "mkv", "webm", "m4v"].contains(&extension.as_str()))
            .unwrap_or_else(|| "mp4".to_owned());
        let name = format!("video.{extension}");
        let part = self.folder.join(format!("{name}.part"));
        let mut have = std::fs::metadata(&part).map_or(0, |meta| meta.len());
        let mut request = fetcher.request(&self.item.url);
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let mut response = request
            .send()
            .map_err(|error| format!("Couldn't reach the stream: {error}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(Stop::Failed(link_error(status)));
        }
        if have > 0 && status.as_u16() != 206 {
            // The server ignored the range: start over.
            have = 0;
        }
        let total = response.content_length().map(|length| length + have);
        let mut output = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(&part)
            .map_err(|error| format!("Couldn't write the download: {error}"))?;
        let mut buffer = vec![0_u8; 256 * 1024];
        let mut bytes = have;
        let mut reported = Instant::now();
        loop {
            self.cancelled()?;
            let read = response
                .read(&mut buffer)
                .map_err(|error| format!("The download was interrupted: {error}"))?;
            if read == 0 {
                break;
            }
            output
                .write_all(&buffer[..read])
                .map_err(|error| format!("Couldn't write the download: {error}"))?;
            bytes += read as u64;
            if reported.elapsed() > Duration::from_millis(400) {
                reported = Instant::now();
                self.send(Event::Progress {
                    id: self.item.id.clone(),
                    done: (bytes / 1_048_576) as u32,
                    total: total.map_or(0, |total| (total / 1_048_576).max(1) as u32),
                    bytes,
                });
            }
        }
        drop(output);
        if total.is_some_and(|total| bytes < total) {
            return Err(Stop::Failed(
                "The download ended early. Resume to finish it.".to_owned(),
            ));
        }
        std::fs::rename(&part, self.folder.join(&name))
            .map_err(|error| format!("Couldn't finish the download: {error}"))?;
        Ok((name, bytes))
    }

    /// An HLS stream: the best variant and its audio, segment by segment, then local playlists.
    fn download_hls(&self, fetcher: &Fetcher) -> Result<(String, u64), Stop> {
        let base =
            Url::parse(&self.item.url).map_err(|_| "The stream link isn't valid.".to_owned())?;
        let text = fetcher.text(&base)?;
        let (video_url, audio_url) = if text.contains("#EXT-X-STREAM-INF") {
            let master = parse_master(&text, &base);
            let variant = master
                .variants
                .iter()
                .max_by_key(|variant| (variant.bandwidth, variant.height))
                .ok_or_else(|| "The stream has no video.".to_owned())?;
            let audio = variant.audio.as_ref().and_then(|group| {
                let renditions: Vec<&Rendition> = master
                    .audio
                    .iter()
                    .filter(|rendition| rendition.group == *group && rendition.url.is_some())
                    .collect();
                renditions
                    .iter()
                    .find(|rendition| rendition.default)
                    .or(renditions.first())
                    .and_then(|rendition| rendition.url.clone())
            });
            (variant.url.clone(), audio)
        } else {
            (base.clone(), None)
        };
        let video = if video_url == base {
            parse_media(&text, &base)
        } else {
            parse_media(&fetcher.text(&video_url)?, &video_url)
        };
        if video.segments.is_empty() {
            return Err(Stop::Failed("The stream has no segments.".to_owned()));
        }
        let audio = match &audio_url {
            Some(url) => Some(parse_media(&fetcher.text(url)?, url)),
            None => None,
        };
        let total = (video.segments.len()
            + video.init.is_some() as usize
            + audio.as_ref().map_or(0, |audio| {
                audio.segments.len() + audio.init.is_some() as usize
            })) as u32;
        let mut progress = Progress {
            done: 0,
            total,
            bytes: 0,
            reported: Instant::now(),
        };
        self.save_rendition(fetcher, &video, "v", &mut progress)?;
        if let Some(audio) = &audio {
            self.save_rendition(fetcher, audio, "a", &mut progress)?;
        }
        let write = |name: &str, text: String| {
            std::fs::write(self.folder.join(name), text)
                .map_err(|error| Stop::Failed(format!("Couldn't write the playlist: {error}")))
        };
        write("v.m3u8", local_playlist(&video, "v"))?;
        let entry = if let Some(audio) = &audio {
            write("a.m3u8", local_playlist(audio, "a"))?;
            write("master.m3u8", master_playlist("v.m3u8", "a.m3u8"))?;
            "master.m3u8"
        } else {
            "v.m3u8"
        };
        Ok((entry.to_owned(), progress.bytes))
    }

    /// Saves every segment of `playlist` under `prefix/`, skipping those already saved.
    fn save_rendition(
        &self,
        fetcher: &Fetcher,
        playlist: &MediaPlaylist,
        prefix: &str,
        progress: &mut Progress,
    ) -> Result<(), Stop> {
        let folder = self.folder.join(prefix);
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("Couldn't create the download folder: {error}"))?;
        let mut keys: HashMap<String, Vec<u8>> = HashMap::new();
        let mut save = |name: &str,
                        url: &Url,
                        range: Option<(u64, u64)>,
                        key: Option<(&Key, u64)>,
                        progress: &mut Progress|
         -> Result<(), Stop> {
            self.cancelled()?;
            let path = folder.join(name);
            if let Ok(meta) = std::fs::metadata(&path)
                && meta.len() > 0
            {
                progress.bytes += meta.len();
                progress.done += 1;
                return Ok(());
            }
            let mut data = fetcher.bytes(url, range)?;
            if let Some((key, sequence)) = key {
                let secret = match keys.get(key.url.as_str()) {
                    Some(secret) => secret.clone(),
                    None => {
                        let secret = fetcher.bytes(&key.url, None)?;
                        keys.insert(key.url.to_string(), secret.clone());
                        secret
                    }
                };
                let iv = key.iv.unwrap_or_else(|| sequence_iv(sequence));
                data = decrypt_aes128(&data, &secret, &iv)?;
            }
            let start = media_start(&data);
            let temporary = folder.join(format!("{name}.tmp"));
            std::fs::write(&temporary, &data[start..])
                .and_then(|()| std::fs::rename(&temporary, &path))
                .map_err(|error| format!("Couldn't write the download: {error}"))?;
            progress.bytes += (data.len() - start) as u64;
            progress.done += 1;
            if progress.reported.elapsed() > Duration::from_millis(300) {
                progress.reported = Instant::now();
                self.send(Event::Progress {
                    id: self.item.id.clone(),
                    done: progress.done,
                    total: progress.total,
                    bytes: progress.bytes,
                });
            }
            Ok(())
        };
        if let Some(init) = &playlist.init {
            save("init.mp4", &init.url, init.range, None, progress)?;
        }
        for (index, segment) in playlist.segments.iter().enumerate() {
            let key = segment.key.as_ref().map(|key| (key, segment.sequence));
            save(
                &segment_name(playlist, index),
                &segment.url,
                segment.range,
                key,
                progress,
            )?;
        }
        Ok(())
    }

    /// The stream's subtitles, saved next to the video for offline playback.
    fn download_subtitles(&self, fetcher: &Fetcher) -> Vec<(String, String, String)> {
        let mut saved = Vec::new();
        for (index, subtitle) in self.item.subtitles.iter().enumerate() {
            let Ok(url) = Url::parse(&subtitle.url) else {
                continue;
            };
            let extension = if url.path().to_lowercase().ends_with(".srt") {
                "srt"
            } else {
                "vtt"
            };
            let name = format!("subtitle-{}.{extension}", index + 1);
            let path = self.folder.join(&name);
            let ok = path.exists()
                || fetcher
                    .bytes(&url, None)
                    .ok()
                    .is_some_and(|data| std::fs::write(&path, data).is_ok());
            if ok {
                saved.push((name, subtitle.label.clone(), subtitle.language.clone()));
            }
        }
        saved
    }
}

struct Progress {
    done: u32,
    total: u32,
    bytes: u64,
    reported: Instant,
}

/// Requests with the headers the stream's CDN expects.
struct Fetcher {
    client: reqwest::blocking::Client,
    headers: Vec<(String, String)>,
}

impl Fetcher {
    fn request(&self, url: &str) -> reqwest::blocking::RequestBuilder {
        let mut request = self.client.get(url);
        for (name, value) in &self.headers {
            let lower = name.to_ascii_lowercase();
            if ![
                "range",
                "if-range",
                "accept-encoding",
                "host",
                "content-length",
            ]
            .contains(&lower.as_str())
            {
                request = request.header(name, value);
            }
        }
        request
    }

    /// The body of `url` (or `range` of it: length and offset), with a few retries.
    fn bytes(&self, url: &Url, range: Option<(u64, u64)>) -> Result<Vec<u8>, Stop> {
        let mut last = String::new();
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(600 * attempt as u64));
            }
            let mut request = self.request(url.as_str());
            if let Some((length, offset)) = range {
                request = request.header(
                    "Range",
                    format!("bytes={offset}-{}", offset + length.max(1) - 1),
                );
            }
            match request.send() {
                Ok(response) if response.status().is_success() => match response.bytes() {
                    Ok(body) => return Ok(body.to_vec()),
                    Err(error) => last = format!("The download was interrupted: {error}"),
                },
                Ok(response) => {
                    let status = response.status();
                    if status.as_u16() == 403 {
                        let mut headers: Vec<(&str, &str)> = self
                            .headers
                            .iter()
                            .filter(|(name, _)| {
                                !matches!(
                                    name.to_ascii_lowercase().as_str(),
                                    "range" | "host" | "content-length"
                                )
                            })
                            .map(|(n, v)| (n.as_str(), v.as_str()))
                            .collect();
                        if !headers
                            .iter()
                            .any(|(n, _)| n.eq_ignore_ascii_case("user-agent"))
                        {
                            headers.push(("User-Agent", extractor::BROWSER_USER_AGENT));
                        }
                        let range_header;
                        if let Some((length, offset)) = range {
                            range_header = format!("bytes={offset}-{}", offset + length.max(1) - 1);
                            headers.push(("Range", &range_header));
                        }
                        if let Some(bytes) =
                            extractor::curl_bytes(url.as_str(), &headers, Duration::from_secs(60))
                        {
                            return Ok(bytes);
                        }
                    }
                    last = link_error(status);
                    if status.is_client_error() && status.as_u16() != 429 {
                        break;
                    }
                }
                Err(error) => last = format!("Couldn't reach the stream: {error}"),
            }
        }
        Err(Stop::Failed(last))
    }

    fn text(&self, url: &Url) -> Result<String, Stop> {
        let bytes = self.bytes(url, None)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn link_error(status: reqwest::StatusCode) -> String {
    if matches!(status.as_u16(), 401 | 403 | 404 | 410) {
        "The stream link expired. Retry finds a new one.".to_owned()
    } else {
        format!("The stream answered HTTP {status}.")
    }
}

// ---- HLS playlists ---------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Variant {
    url: Url,
    bandwidth: u64,
    height: u32,
    audio: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Rendition {
    group: String,
    url: Option<Url>,
    default: bool,
}

#[derive(Debug, Default, PartialEq)]
struct Master {
    variants: Vec<Variant>,
    audio: Vec<Rendition>,
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    url: Url,
    iv: Option<[u8; 16]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Init {
    url: Url,
    range: Option<(u64, u64)>,
}

#[derive(Debug, PartialEq)]
struct Segment {
    url: Url,
    duration: f64,
    /// Length and offset, for byte-range segments.
    range: Option<(u64, u64)>,
    key: Option<Key>,
    sequence: u64,
}

#[derive(Debug, Default, PartialEq)]
struct MediaPlaylist {
    segments: Vec<Segment>,
    init: Option<Init>,
}

/// Splits an HLS attribute list (`KEY=value,KEY="quoted, value"`).
fn attributes(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let Some(equals) = rest.find('=') else {
            break;
        };
        let name = rest[..equals].trim().to_uppercase();
        rest = &rest[equals + 1..];
        let value;
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            value = quoted[..end].to_owned();
            rest = quoted.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            value = rest[..end].trim().to_owned();
            rest = &rest[end..];
        }
        map.insert(name, value);
        rest = rest.trim_start_matches(',').trim_start();
    }
    map
}

fn parse_master(text: &str, base: &Url) -> Master {
    let mut master = Master::default();
    let mut pending: Option<HashMap<String, String>> = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending = Some(attributes(rest));
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = attributes(rest);
            if attrs.get("TYPE").map(String::as_str) == Some("AUDIO") {
                master.audio.push(Rendition {
                    group: attrs.get("GROUP-ID").cloned().unwrap_or_default(),
                    url: attrs.get("URI").and_then(|uri| base.join(uri).ok()),
                    default: attrs.get("DEFAULT").map(String::as_str) == Some("YES"),
                });
            }
        } else if !line.starts_with('#')
            && let Some(attrs) = pending.take()
            && let Ok(url) = base.join(line)
        {
            let height = attrs
                .get("RESOLUTION")
                .and_then(|resolution| resolution.split('x').nth(1))
                .and_then(|height| height.parse().ok())
                .unwrap_or(0);
            master.variants.push(Variant {
                url,
                bandwidth: attrs
                    .get("BANDWIDTH")
                    .and_then(|bandwidth| bandwidth.parse().ok())
                    .unwrap_or(0),
                height,
                audio: attrs.get("AUDIO").cloned(),
            });
        }
    }
    master
}

/// "length[@offset]"; without an offset the range follows the previous one.
fn byte_range(text: &str, previous_end: u64) -> Option<(u64, u64)> {
    let (length, offset) = match text.split_once('@') {
        Some((length, offset)) => (length.trim().parse().ok()?, offset.trim().parse().ok()?),
        None => (text.trim().parse().ok()?, previous_end),
    };
    Some((length, offset))
}

fn parse_iv(text: &str) -> Option<[u8; 16]> {
    let hex = text
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    let hex = format!("{hex:0>32}");
    let mut iv = [0_u8; 16];
    for (index, byte) in iv.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(iv)
}

/// The IV HLS uses when a key gives none: the segment's media sequence number.
fn sequence_iv(sequence: u64) -> [u8; 16] {
    let mut iv = [0_u8; 16];
    iv[8..].copy_from_slice(&sequence.to_be_bytes());
    iv
}

fn parse_media(text: &str, base: &Url) -> MediaPlaylist {
    let mut playlist = MediaPlaylist::default();
    let mut sequence = 0_u64;
    let mut duration = 0.0;
    let mut range: Option<(u64, u64)> = None;
    let mut previous_end = 0_u64;
    let mut key: Option<Key> = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            duration = rest
                .split(',')
                .next()
                .and_then(|seconds| seconds.trim().parse().ok())
                .unwrap_or(0.0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            range = byte_range(rest, previous_end);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = attributes(rest);
            key = match attrs.get("METHOD").map(|method| method.to_uppercase()) {
                Some(method) if method == "AES-128" => attrs
                    .get("URI")
                    .and_then(|uri| base.join(uri).ok())
                    .map(|url| Key {
                        url,
                        iv: attrs.get("IV").and_then(|iv| parse_iv(iv)),
                    }),
                _ => None,
            };
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if playlist.init.is_none() {
                let attrs = attributes(rest);
                if let Some(url) = attrs.get("URI").and_then(|uri| base.join(uri).ok()) {
                    playlist.init = Some(Init {
                        url,
                        range: attrs
                            .get("BYTERANGE")
                            .and_then(|range| byte_range(range, 0)),
                    });
                }
            }
        } else if !line.starts_with('#')
            && let Ok(url) = base.join(line)
        {
            if let Some((length, offset)) = range {
                previous_end = offset + length;
            }
            playlist.segments.push(Segment {
                url,
                duration,
                range: range.take(),
                key: key.clone(),
                sequence,
            });
            sequence += 1;
            duration = 0.0;
        }
    }
    playlist
}

/// "00001.ts", "00001.m4s" for fragmented MP4, or "00001.aac".
fn segment_name(playlist: &MediaPlaylist, index: usize) -> String {
    let path = playlist.segments[index].url.path().to_lowercase();
    let extension = if playlist.init.is_some() || path.ends_with(".m4s") || path.ends_with(".mp4") {
        "m4s"
    } else if path.ends_with(".aac") {
        "aac"
    } else {
        "ts"
    };
    format!("{:05}.{extension}", index + 1)
}

/// A local VOD playlist over the saved segments in `prefix/`.
fn local_playlist(playlist: &MediaPlaylist, prefix: &str) -> String {
    let target = playlist
        .segments
        .iter()
        .map(|segment| segment.duration)
        .fold(1.0_f64, f64::max)
        .ceil();
    let mut text = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n"
    );
    if playlist.init.is_some() {
        text.push_str(&format!("#EXT-X-MAP:URI=\"{prefix}/init.mp4\"\n"));
    }
    for (index, segment) in playlist.segments.iter().enumerate() {
        text.push_str(&format!(
            "#EXTINF:{:.3},\n{prefix}/{}\n",
            segment.duration,
            segment_name(playlist, index)
        ));
    }
    text.push_str("#EXT-X-ENDLIST\n");
    text
}

/// A master playlist joining the saved video and its separate audio.
fn master_playlist(video: &str, audio: &str) -> String {
    format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Audio\",DEFAULT=YES,AUTOSELECT=YES,URI=\"{audio}\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"audio\"\n{video}\n"
    )
}

fn decrypt_aes128(data: &[u8], key: &[u8], iv: &[u8; 16]) -> Result<Vec<u8>, Stop> {
    use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
    if key.len() != 16 {
        return Err(Stop::Failed(
            "The stream's decryption key isn't valid.".to_owned(),
        ));
    }
    cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv)
        .map_err(|_| Stop::Failed("The stream's decryption key isn't valid.".to_owned()))?
        .decrypt_padded_vec_mut::<Pkcs7>(data)
        .map_err(|_| Stop::Failed("Couldn't decrypt a segment of the stream.".to_owned()))
}

/// Where the media really starts: the first MPEG-TS sync byte that repeats every 188 bytes, or
/// the first MP4 box. Some hosts put a fake image header in front of segments. Zero when the
/// segment already starts cleanly or nothing is recognised.
fn media_start(data: &[u8]) -> usize {
    let window = data.len().min(64 * 1024);
    for start in 0..window {
        if data[start] == 0x47
            && data.get(start + 188) == Some(&0x47)
            && data.get(start + 376) == Some(&0x47)
        {
            return start;
        }
        if start + 8 <= data.len()
            && [&b"ftyp"[..], b"styp", b"moof", b"moov", b"sidx"]
                .contains(&&data[start + 4..start + 8])
        {
            return start;
        }
    }
    0
}

// ---- What the buttons show -------------------------------------------------------------

/// A download's state, for buttons elsewhere in the app.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub status: Status,
    pub fraction: f32,
}

impl State {
    pub fn of(item: &Item) -> Self {
        Self {
            status: item.status.clone(),
            fraction: item.fraction(),
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(
            self.status,
            Status::Queued | Status::Resolving | Status::Downloading
        )
    }
}

impl Manager {
    /// The state of this movie's or episode's download, if it has one.
    pub fn state(&self, title: &Title, season: u32, episode: u32) -> Option<State> {
        self.get(title, season, episode).map(State::of)
    }
}

/// What clicking the download button does now.
pub fn action_hint(state: Option<&State>) -> &'static str {
    match state.map(|state| &state.status) {
        None => "Download",
        Some(Status::Done) => "Downloaded · open Downloads",
        Some(Status::Paused) => "Paused · click to resume",
        Some(Status::Failed(_)) => "Download failed · click to retry",
        Some(_) => "Downloading · click to pause",
    }
}

/// Material's Download: an arrow onto a line.
pub fn download_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    let stroke = Stroke::new((size / 11.0).max(1.6), color);
    painter.line_segment(
        [center + vec2(0.0, -h * 0.85), center + vec2(0.0, h * 0.3)],
        stroke,
    );
    painter.add(Shape::line(
        vec![
            center + vec2(-h * 0.5, -h * 0.15),
            center + vec2(0.0, h * 0.35),
            center + vec2(h * 0.5, -h * 0.15),
        ],
        stroke,
    ));
    painter.line_segment(
        [
            center + vec2(-h * 0.8, h * 0.8),
            center + vec2(h * 0.8, h * 0.8),
        ],
        stroke,
    );
}

/// The download button's face: an arrow, a progress ring, pause bars, "!" or a tick.
pub fn state_glyph(
    painter: &Painter,
    center: Pos2,
    size: f32,
    state: Option<&State>,
    color: Color32,
    time: f64,
) {
    let h = size / 2.0;
    let stroke = Stroke::new((size / 10.0).max(1.6), color);
    let Some(state) = state else {
        download_icon(painter, center, size, color);
        return;
    };
    let arc = |from: f32, to: f32, stroke: Stroke| {
        let steps = 32;
        let points: Vec<Pos2> = (0..=steps)
            .map(|step| {
                let angle = from + (to - from) * step as f32 / steps as f32;
                center + vec2(angle.cos(), angle.sin()) * h
            })
            .collect();
        painter.add(Shape::line(points, stroke));
    };
    let top = -std::f32::consts::FRAC_PI_2;
    match &state.status {
        Status::Done => {
            painter.add(Shape::line(
                vec![
                    center + vec2(-h * 0.6, 0.0),
                    center + vec2(-h * 0.15, h * 0.45),
                    center + vec2(h * 0.65, -h * 0.45),
                ],
                Stroke::new((size / 8.0).max(1.8), color),
            ));
        }
        Status::Failed(_) => {
            painter.circle_stroke(center, h, stroke);
            painter.line_segment(
                [center + vec2(0.0, -h * 0.5), center + vec2(0.0, h * 0.1)],
                stroke,
            );
            painter.circle_filled(center + vec2(0.0, h * 0.45), size / 14.0, color);
        }
        Status::Paused => {
            painter.circle_stroke(
                center,
                h,
                Stroke::new(stroke.width, color.gamma_multiply(0.35)),
            );
            arc(top, top + std::f32::consts::TAU * state.fraction, stroke);
            download_icon(painter, center, size * 0.55, color);
        }
        Status::Queued | Status::Resolving => {
            painter.circle_stroke(
                center,
                h,
                Stroke::new(stroke.width, color.gamma_multiply(0.35)),
            );
            let start = (time * 4.0) as f32;
            arc(start, start + 1.6, stroke);
        }
        Status::Downloading => {
            painter.circle_stroke(
                center,
                h,
                Stroke::new(stroke.width, color.gamma_multiply(0.35)),
            );
            arc(
                top,
                top + std::f32::consts::TAU * state.fraction.max(0.02),
                stroke,
            );
            for side in [-1.0, 1.0] {
                painter.rect_filled(
                    Rect::from_center_size(
                        center + vec2(side * h * 0.22, 0.0),
                        vec2(h * 0.2, h * 0.75),
                    ),
                    1.0,
                    color,
                );
            }
        }
    }
}

/// "1.2 GB".
pub fn size_label(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1e9 {
        format!("{:.2} GB", bytes / 1e9)
    } else if bytes >= 1e6 {
        format!("{:.0} MB", bytes / 1e6)
    } else {
        format!("{:.0} KB", (bytes / 1e3).max(1.0))
    }
}

/// Opens `folder` in the system's file manager.
fn reveal(folder: &Path) {
    let _ = std::fs::create_dir_all(folder);
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(folder).spawn();
}

impl Vortex {
    /// Debug builds only: `VORTEX_DEBUG_DOWNLOADS=<url>[;<url>…]` queues those streams as test
    /// downloads (an episode, then movies) and opens Downloads; `VORTEX_DEBUG_DOWNLOADS_PLAY=1`
    /// then plays the first one that finishes. Use with `VORTEX_APP_ID` and
    /// `VORTEX_DOWNLOADS_DIR`.
    #[cfg(debug_assertions)]
    pub(crate) fn debug_downloads(&mut self, ctx: &Context) {
        if let Some(urls) = std::env::var("VORTEX_DEBUG_DOWNLOADS")
            .ok()
            .filter(|urls| !urls.is_empty())
        {
            // SAFETY: only read on the UI thread, before anything else reads it.
            unsafe { std::env::remove_var("VORTEX_DEBUG_DOWNLOADS") };
            self.debug_profile();
            for (index, url) in urls.split(';').enumerate() {
                // "tv:<id>:<season>:<episode>" or "movie:<id>": a real title, resolved as usual.
                let parts: Vec<&str> = url.split(':').collect();
                if let (Some(kind), Some(id)) = (
                    match parts.first() {
                        Some(&"tv") => Some(Kind::Tv),
                        Some(&"movie") => Some(Kind::Movie),
                        Some(&"anime") => Some(Kind::Anime),
                        _ => None,
                    },
                    parts.get(1).and_then(|id| id.parse().ok()),
                ) && let Ok(title) = catalog::fetch_title(kind, id)
                {
                    let number =
                        |index: usize| parts.get(index).and_then(|n| n.parse().ok()).unwrap_or(1);
                    self.downloads
                        .add(&title, number(2), number(3), None, title.backdrop());
                    continue;
                }
                let series = index == 0;
                let title: Title = serde_json::from_value(serde_json::json!({
                    "id": 900_000 + index,
                    "media_type": if series { "tv" } else { "movie" },
                    "name": format!("Test download {}", index + 1),
                    "title": if series { None } else { Some(format!("Test download {}", index + 1)) },
                }))
                .expect("test title");
                self.downloads
                    .add(&title, 1, 1, Some("Pilot".to_owned()), None);
                if let Some(item) = self.downloads.items.first_mut() {
                    item.url = url.to_owned();
                    item.server = "Test server".to_owned();
                }
            }
            self.navigate(Page::Downloads);
        }
        if let Ok(wanted) = std::env::var("VORTEX_DEBUG_DOWNLOADS_PLAY")
            && self.playback.is_none()
            && let Some(item) = self
                .downloads
                .items
                .iter()
                .find(|item| {
                    item.status == Status::Done && (wanted == "1" || item.id.contains(&wanted))
                })
                .cloned()
        {
            // SAFETY: as above.
            unsafe { std::env::remove_var("VORTEX_DEBUG_DOWNLOADS_PLAY") };
            self.debug_profile();
            self.start_playback(&item.title, item.season, item.episode, ctx);
        }
    }
}

// ---- The Downloads page ------------------------------------------------------------------

#[derive(Default)]
struct PageActions {
    back: bool,
    play: Option<Item>,
    pause: Option<String>,
    resume: Option<String>,
    retry: Option<String>,
    delete: Option<String>,
    reveal: bool,
}

impl Vortex {
    /// Downloads, as the app's: transfers in progress, then what's ready to watch offline.
    pub(crate) fn downloads_page(&mut self, ui: &mut Ui) {
        let mut actions = PageActions::default();
        let width = ui.available_width().min(860.0);
        let side = ((ui.available_width() - width) / 2.0).max(0.0);
        let time = ui.input(|input| input.time);
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.set_width(width);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                    let response = response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Back (Esc)");
                    ui.painter().rect_filled(
                        rect,
                        12,
                        if response.hovered() { HOVER } else { PANEL },
                    );
                    draw_icon(ui.painter(), Icon::Back, rect.center(), 16.0, TEXT);
                    actions.back = response.clicked();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Downloads").font(display(26.0)).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        actions.reveal = pill(ui, "Open folder", false, 34.0, 13.5)
                            .on_hover_text("Show the downloads folder")
                            .clicked();
                    });
                });
                ui.add_space(8.0);
                let total: u64 = self.downloads.items.iter().map(|item| item.bytes).sum();
                ui.label(
                    RichText::new(format!(
                        "{} · {} on this computer",
                        self.downloads.dir().display(),
                        size_label(total)
                    ))
                    .size(13.0)
                    .color(MUTED),
                );
                ui.add_space(20.0);

                let items = self.downloads.items.clone();
                if items.is_empty() {
                    empty_state(
                        ui,
                        "No downloads yet",
                        "Use the download button on a movie's page or on an episode to watch \
                         without a connection.",
                    );
                    return;
                }
                let (done, active): (Vec<Item>, Vec<Item>) = items
                    .into_iter()
                    .partition(|item| item.status == Status::Done);
                for (heading, group) in [("In progress", active), ("Downloaded", done)] {
                    if group.is_empty() {
                        continue;
                    }
                    ui.label(
                        RichText::new(heading.to_uppercase())
                            .font(semibold(13.0))
                            .extra_letter_spacing(1.5)
                            .color(MUTED),
                    );
                    ui.add_space(10.0);
                    for item in &group {
                        let speed = self.downloads.speed(&item.id);
                        download_row(
                            ui,
                            &mut self.art,
                            &self.network,
                            item,
                            speed,
                            time,
                            &mut actions,
                        );
                        ui.add_space(10.0);
                    }
                    ui.add_space(16.0);
                }
                if self.downloads.items.iter().any(Item::active) {
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
            });
        });
        if actions.reveal {
            reveal(self.downloads.dir());
        }
        if let Some(id) = actions.pause {
            self.downloads.pause(&id);
        }
        if let Some(id) = actions.resume {
            self.downloads.resume(&id);
        }
        if let Some(id) = actions.retry {
            self.downloads.retry(&id);
        }
        if let Some(id) = actions.delete {
            self.downloads.delete(&id);
        }
        if let Some(item) = actions.play {
            self.start_playback(&item.title, item.season, item.episode, ui.ctx());
        } else if actions.back {
            self.go_back();
        }
    }
}

/// One download: a picture, the title and episode, its status and progress, and its buttons.
fn download_row(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    item: &Item,
    speed: Option<f64>,
    time: f64,
    actions: &mut PageActions,
) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 104.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 18, CARD);
    let thumb = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(142.0, 80.0));
    painter.rect_filled(thumb, 12, PANEL);
    let picture = item.still.clone().or_else(|| item.title.backdrop());
    if let Some(image) = art.get(network, true, picture) {
        cover(painter, thumb, image, 12);
    }
    let left = thumb.right() + 16.0;
    let buttons = 3.0 * 40.0 + 2.0 * 8.0;
    let text_width = (rect.right() - 16.0 - buttons - 16.0 - left).max(80.0);
    let title = fitted_text(ui, item.title.name(), strong(16.0), TEXT, text_width, 1);
    let title_height = title.size().y;
    let top = rect.top() + 16.0;
    ui.painter().galley(pos2(left, top), title, TEXT);
    let subtitle = if item.is_series() {
        match &item.episode_name {
            Some(name) if !name.is_empty() => {
                format!("S{} E{} · {name}", item.season, item.episode)
            }
            _ => format!("S{} E{}", item.season, item.episode),
        }
    } else {
        let year = item.title.year();
        if year.is_empty() {
            "Movie".to_owned()
        } else {
            format!("Movie · {year}")
        }
    };
    let subtitle = fitted_text(
        ui,
        &subtitle,
        FontId::proportional(13.5),
        SOFT_TEXT,
        text_width,
        1,
    );
    ui.painter()
        .galley(pos2(left, top + title_height + 2.0), subtitle, SOFT_TEXT);
    let percent = (item.fraction() * 100.0).round() as u32;
    let (status, status_color) = match &item.status {
        Status::Queued => ("Waiting to start".to_owned(), MUTED),
        Status::Resolving => ("Finding a stream…".to_owned(), MUTED),
        Status::Downloading => {
            let mut text = format!("Downloading {percent}% · {}", size_label(item.bytes));
            if let Some(speed) = speed {
                text.push_str(&format!(" · {}/s", size_label(speed as u64)));
            }
            (text, SOFT_TEXT)
        }
        Status::Paused => (
            format!("Paused at {percent}% · {}", size_label(item.bytes)),
            MUTED,
        ),
        Status::Failed(message) => (message.clone(), DANGER),
        Status::Done => {
            let mut text = format!("Ready to watch offline · {}", size_label(item.bytes));
            if !item.server.is_empty() {
                text.push_str(&format!(" · {}", item.server));
            }
            (text, MUTED)
        }
    };
    let status = fitted_text(
        ui,
        &status,
        FontId::proportional(13.0),
        status_color,
        text_width,
        1,
    );
    ui.painter()
        .galley(pos2(left, rect.bottom() - 34.0), status, status_color);
    if item.status != Status::Done {
        let track = Rect::from_min_size(pos2(left, rect.bottom() - 14.0), vec2(text_width, 4.0));
        let painter = ui.painter();
        painter.rect_filled(track, 2, Color32::from_white_alpha(40));
        if matches!(item.status, Status::Queued | Status::Resolving) {
            // Busy, without a known amount yet: a short bar moving across.
            let span = track.width() * 0.25;
            let x = track.left() + ((time * 0.6).fract() as f32) * (track.width() - span);
            painter.rect_filled(
                Rect::from_min_size(pos2(x, track.top()), vec2(span, 4.0)),
                2,
                ACCENT.gamma_multiply(0.6),
            );
        } else {
            painter.rect_filled(
                Rect::from_min_size(track.min, vec2(track.width() * item.fraction(), 4.0)),
                2,
                if matches!(item.status, Status::Failed(_)) {
                    DANGER
                } else {
                    ACCENT
                },
            );
        }
    }

    // Buttons, from the right: delete, then pause / resume / retry, then play.
    let mut x = rect.right() - 16.0 - 40.0;
    let y = rect.center().y - 20.0;
    let mut button = |ui: &mut Ui, id: &str, hint: &str, accent: bool| {
        let area = Rect::from_min_size(pos2(x, y), Vec2::splat(40.0));
        x -= 48.0;
        let response = ui
            .interact(area, Id::new((item.id.as_str(), id)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
        let fill = if accent {
            if response.hovered() {
                Color32::from_gray(222)
            } else {
                TEXT
            }
        } else if response.hovered() {
            HOVER
        } else {
            PANEL
        };
        ui.painter().circle_filled(area.center(), 20.0, fill);
        (area.center(), response.clicked())
    };
    // Delete asks for a second click.
    let key = Id::new(("confirm delete", item.id.as_str()));
    let asked: Option<f64> = ui.ctx().data(|data| data.get_temp(key));
    let confirming = asked.is_some_and(|at| time - at < 4.0);
    let (center, clicked) = button(
        ui,
        "delete",
        if confirming {
            "Click again to delete the files"
        } else {
            "Delete"
        },
        false,
    );
    trash_icon(
        ui.painter(),
        center,
        if confirming { DANGER } else { SOFT_TEXT },
    );
    if clicked {
        if confirming {
            ui.ctx().data_mut(|data| data.remove::<f64>(key));
            actions.delete = Some(item.id.clone());
        } else {
            ui.ctx().data_mut(|data| data.insert_temp(key, time));
        }
    }
    if confirming {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
    match &item.status {
        Status::Done => {}
        Status::Paused => {
            let (center, clicked) = button(ui, "resume", "Resume", false);
            download_icon(ui.painter(), center, 18.0, TEXT);
            if clicked {
                actions.resume = Some(item.id.clone());
            }
        }
        Status::Failed(_) => {
            let (center, clicked) = button(ui, "retry", "Retry with a fresh stream", false);
            retry_icon(ui.painter(), center, TEXT);
            if clicked {
                actions.retry = Some(item.id.clone());
            }
        }
        _ => {
            let (center, clicked) = button(ui, "pause", "Pause", false);
            for side in [-1.0, 1.0] {
                ui.painter().rect_filled(
                    Rect::from_center_size(center + vec2(side * 3.5, 0.0), vec2(3.5, 13.0)),
                    1.0,
                    TEXT,
                );
            }
            if clicked {
                actions.pause = Some(item.id.clone());
            }
        }
    }
    if item.status == Status::Done {
        let (center, clicked) = button(ui, "play", "Play offline", true);
        play_icon(ui.painter(), center + vec2(1.5, 0.0), 15.0, INK);
        if clicked {
            actions.play = Some(item.clone());
        }
    }
}

fn trash_icon(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.7_f32, color);
    let body = Rect::from_center_size(center + vec2(0.0, 2.0), vec2(11.0, 12.0));
    painter.rect_stroke(body, 2, stroke, StrokeKind::Middle);
    painter.line_segment(
        [center + vec2(-7.5, -5.5), center + vec2(7.5, -5.5)],
        stroke,
    );
    painter.line_segment(
        [center + vec2(-2.5, -8.0), center + vec2(2.5, -8.0)],
        stroke,
    );
    for x in [-2.5, 2.5] {
        painter.line_segment([center + vec2(x, -1.0), center + vec2(x, 5.0)], stroke);
    }
}

fn retry_icon(painter: &Painter, center: Pos2, color: Color32) {
    let radius = 7.0;
    let points: Vec<Pos2> = (0..=20)
        .map(|step| {
            let angle = 0.35 + 5.4 * step as f32 / 20.0;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    let tip = *points.last().expect("points");
    painter.add(Shape::line(points, Stroke::new(1.8_f32, color)));
    painter.add(Shape::convex_polygon(
        vec![
            tip + vec2(-1.0, -4.5),
            tip + vec2(4.5, 1.0),
            tip + vec2(-2.5, 2.5),
        ],
        color,
        Stroke::NONE,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example/path/master.m3u8").unwrap()
    }

    #[test]
    fn picks_the_best_variant_and_its_audio() {
        let master = parse_master(
            "#EXTM3U\n\
             #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"audio/en.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,AUDIO=\"aud\"\nlow.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO=\"aud\",CODECS=\"avc1,mp4a\"\nhttps://other.example/high.m3u8\n",
            &base(),
        );
        assert_eq!(master.variants.len(), 2);
        let best = master
            .variants
            .iter()
            .max_by_key(|v| (v.bandwidth, v.height))
            .unwrap();
        assert_eq!(best.url.as_str(), "https://other.example/high.m3u8");
        assert_eq!(best.height, 1080);
        assert_eq!(best.audio.as_deref(), Some("aud"));
        assert_eq!(
            master.audio[0].url.as_ref().unwrap().as_str(),
            "https://cdn.example/path/audio/en.m3u8"
        );
        assert!(master.audio[0].default);
    }

    #[test]
    fn parses_media_playlists() {
        let playlist = parse_media(
            "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x0000000000000000000000000000000A\n\
             #EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n\
             #EXTINF:6.006,\n#EXT-X-BYTERANGE:1000@720\nseg.m4s\n\
             #EXTINF:4.5,title\n#EXT-X-BYTERANGE:500\nseg.m4s\n\
             #EXT-X-KEY:METHOD=NONE\n#EXTINF:2,\nlast.m4s\n#EXT-X-ENDLIST\n",
            &base(),
        );
        assert_eq!(playlist.segments.len(), 3);
        let init = playlist.init.as_ref().unwrap();
        assert_eq!(init.url.as_str(), "https://cdn.example/path/init.mp4");
        assert_eq!(init.range, Some((720, 0)));
        let first = &playlist.segments[0];
        assert_eq!(first.sequence, 7);
        assert_eq!(first.duration, 6.006);
        assert_eq!(first.range, Some((1000, 720)));
        assert_eq!(first.key.as_ref().unwrap().iv.unwrap()[15], 10);
        // A range without an offset follows the previous one.
        assert_eq!(playlist.segments[1].range, Some((500, 1720)));
        assert_eq!(playlist.segments[1].duration, 4.5);
        assert!(playlist.segments[2].key.is_none());
        assert_eq!(segment_name(&playlist, 0), "00001.m4s");
    }

    #[test]
    fn ivs_follow_the_sequence() {
        let iv = sequence_iv(258);
        assert_eq!(&iv[..14], &[0; 14]);
        assert_eq!(&iv[14..], &[1, 2]);
        assert_eq!(parse_iv("0x1"), Some(sequence_iv(1)));
    }

    #[test]
    fn decrypts_aes128_segments() {
        use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
        let key = [7_u8; 16];
        let iv = sequence_iv(3);
        let plain = b"a transport stream segment".to_vec();
        let encrypted = cbc::Encryptor::<aes::Aes128>::new_from_slices(&key, &iv)
            .unwrap()
            .encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert!(matches!(decrypt_aes128(&encrypted, &key, &iv), Ok(data) if data == plain));
        assert!(decrypt_aes128(&encrypted, &[1; 8], &iv).is_err());
    }

    #[test]
    fn strips_junk_in_front_of_segments() {
        let mut ts = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        let junk = ts.len();
        for _ in 0..3 {
            let mut packet = vec![0_u8; 188];
            packet[0] = 0x47;
            ts.extend(packet);
        }
        assert_eq!(media_start(&ts), junk);
        let mut mp4 = b"GIF89a....".to_vec();
        let at = mp4.len();
        mp4.extend(b"\0\0\0\x18ftypisom");
        assert_eq!(media_start(&mp4), at);
        assert_eq!(media_start(b"plain data"), 0);
    }

    #[test]
    fn writes_local_playlists() {
        let playlist = parse_media(
            "#EXTM3U\n#EXTINF:6.0,\na.ts\n#EXTINF:3.25,\nb.ts\n#EXT-X-ENDLIST\n",
            &base(),
        );
        let text = local_playlist(&playlist, "v");
        assert!(text.contains("#EXT-X-TARGETDURATION:6\n"));
        assert!(text.contains("#EXTINF:6.000,\nv/00001.ts\n"));
        assert!(text.contains("#EXTINF:3.250,\nv/00002.ts\n"));
        assert!(text.ends_with("#EXT-X-ENDLIST\n"));
        let master = master_playlist("v.m3u8", "a.m3u8");
        assert!(master.contains("URI=\"a.m3u8\""));
        assert!(master.trim_end().ends_with("v.m3u8"));
    }

    #[test]
    fn manages_pause_resume_retry_and_delete() {
        let dir =
            std::env::temp_dir().join(format!("vortex-downloads-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let title: Title = serde_json::from_value(serde_json::json!({
            "id": 42, "name": "Show", "media_type": "tv"
        }))
        .unwrap();
        let mut manager = Manager::at(dir.clone());
        manager.add(&title, 2, 5, Some("Five".to_owned()), None);
        manager.add(&title, 2, 5, None, None);
        assert_eq!(manager.items.len(), 1, "an episode is only queued once");
        let id = manager.items[0].id.clone();
        assert_eq!(id, "tv-42-2-5");
        assert!(manager.items[0].folder.ends_with("Show S02E05 [tv-42-2-5]"));
        manager.pause(&id);
        assert_eq!(manager.items[0].status, Status::Paused);
        manager.resume(&id);
        assert_eq!(manager.items[0].status, Status::Queued);
        manager.items[0].url = "https://cdn.example/old.m3u8".to_owned();
        manager.items[0].status = Status::Failed("expired".to_owned());
        manager.retry(&id);
        assert!(
            manager.items[0].url.is_empty(),
            "retry finds a fresh stream"
        );
        assert_eq!(manager.items[0].status, Status::Queued);
        // The index survives a restart.
        manager.save();
        let reloaded = Manager::at(dir.clone());
        assert_eq!(reloaded.items.len(), 1);
        assert_eq!(reloaded.items[0].episode_name.as_deref(), Some("Five"));
        // A finished download plays from its folder; deleting it removes the files.
        let folder = manager.folder(&manager.items[0]);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("v.m3u8"),
            "#EXTM3U
",
        )
        .unwrap();
        manager.items[0].status = Status::Done;
        manager.items[0].entry = Some("v.m3u8".to_owned());
        assert!(manager.playable(&title, 2, 5).is_some());
        assert!(manager.playable(&title, 2, 6).is_none());
        manager.delete(&id);
        assert!(manager.items.is_empty());
        assert!(!folder.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn splits_attribute_lists() {
        let attrs = attributes(r#"METHOD=AES-128,URI="https://k.example/a,b",IV=0x01"#);
        assert_eq!(attrs["METHOD"], "AES-128");
        assert_eq!(attrs["URI"], "https://k.example/a,b");
        assert_eq!(attrs["IV"], "0x01");
    }
}
