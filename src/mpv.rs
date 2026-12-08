// SPDX-License-Identifier: GPL-3.0-only
//! Native video playback with libmpv, the engine the Vortex app's player uses on iOS.
//!
//! libmpv is loaded when Vortex starts rather than linked, so a missing library shows a
//! clear message instead of stopping the app. Frames are rendered with mpv's OpenGL render
//! API into a texture that egui draws like any other image: there is no web view and no
//! web page anywhere in playback.

use eframe::egui::{self, Color32, Rect, TextureId, Ui, pos2};
use eframe::glow::{self, HasContext};
use libloading::Library;
use serde::Deserialize;
use std::{
    ffi::{CStr, CString, c_char, c_double, c_int, c_void},
    ptr,
    sync::Arc,
};

const FORMAT_NONE: c_int = 0;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;

const EVENT_NONE: c_int = 0;
const EVENT_SHUTDOWN: c_int = 1;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PLAYBACK_RESTART: c_int = 21;
const EVENT_PROPERTY_CHANGE: c_int = 22;

const END_FILE_ERROR: c_int = 4;

const RENDER_PARAM_INVALID: c_int = 0;
const RENDER_PARAM_API_TYPE: c_int = 1;
const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const RENDER_PARAM_OPENGL_FBO: c_int = 3;
const RENDER_PARAM_FLIP_Y: c_int = 4;
const RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct OpenGlInitParams {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
struct OpenGlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

#[repr(C)]
struct Event {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct EventEndFile {
    reason: c_int,
    error: c_int,
}

type Handle = c_void;
type RenderContext = c_void;
type Callback = unsafe extern "C" fn(*mut c_void);

/// The libmpv functions Vortex uses.
struct Api {
    _library: Library,
    create: unsafe extern "C" fn() -> *mut Handle,
    initialize: unsafe extern "C" fn(*mut Handle) -> c_int,
    terminate_destroy: unsafe extern "C" fn(*mut Handle),
    set_option_string: unsafe extern "C" fn(*mut Handle, *const c_char, *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(*mut Handle, *const c_char, *const c_char) -> c_int,
    get_property_string: unsafe extern "C" fn(*mut Handle, *const c_char) -> *mut c_char,
    command: unsafe extern "C" fn(*mut Handle, *mut *const c_char) -> c_int,
    observe_property: unsafe extern "C" fn(*mut Handle, u64, *const c_char, c_int) -> c_int,
    wait_event: unsafe extern "C" fn(*mut Handle, c_double) -> *mut Event,
    set_wakeup_callback: unsafe extern "C" fn(*mut Handle, Option<Callback>, *mut c_void),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    free: unsafe extern "C" fn(*mut c_void),
    render_create:
        unsafe extern "C" fn(*mut *mut RenderContext, *mut Handle, *mut RenderParam) -> c_int,
    render_set_update_callback:
        unsafe extern "C" fn(*mut RenderContext, Option<Callback>, *mut c_void),
    render_update: unsafe extern "C" fn(*mut RenderContext) -> u64,
    render_render: unsafe extern "C" fn(*mut RenderContext, *mut RenderParam) -> c_int,
    render_free: unsafe extern "C" fn(*mut RenderContext),
}

/// Where libmpv is looked for, by platform. A copy next to the executable comes first.
fn library_candidates() -> Vec<std::path::PathBuf> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"]
    } else if cfg!(target_os = "macos") {
        &["libmpv.2.dylib", "libmpv.dylib"]
    } else {
        &["libmpv.so.2", "libmpv.so.1", "libmpv.so"]
    };
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in names {
            candidates.push(dir.join(name));
            if cfg!(target_os = "macos") {
                candidates.push(dir.join("../Frameworks").join(name));
            }
        }
    }
    if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/lib", "/usr/local/lib", "/opt/local/lib"] {
            for name in names {
                candidates.push(std::path::Path::new(dir).join(name));
            }
        }
    }
    // Bare names use the system's own search path.
    candidates.extend(names.iter().map(std::path::PathBuf::from));
    candidates
}

impl Api {
    fn load() -> Result<Self, String> {
        let mut last_error = String::new();
        for candidate in library_candidates() {
            // SAFETY: loading libmpv runs only its own initialisers.
            match unsafe { Library::new(&candidate) } {
                Ok(library) => return Self::from_library(library),
                Err(error) => last_error = error.to_string(),
            }
        }
        Err(format!("libmpv was not found ({last_error})"))
    }

    fn from_library(library: Library) -> Result<Self, String> {
        macro_rules! symbol {
            ($name:literal) => {
                // SAFETY: the signature matches libmpv's client.h / render.h for API 2.x.
                *unsafe { library.get(concat!($name, "\0").as_bytes()) }
                    .map_err(|error| format!("libmpv is missing {}: {error}", $name))?
            };
        }
        Ok(Self {
            create: symbol!("mpv_create"),
            initialize: symbol!("mpv_initialize"),
            terminate_destroy: symbol!("mpv_terminate_destroy"),
            set_option_string: symbol!("mpv_set_option_string"),
            set_property_string: symbol!("mpv_set_property_string"),
            get_property_string: symbol!("mpv_get_property_string"),
            command: symbol!("mpv_command"),
            observe_property: symbol!("mpv_observe_property"),
            wait_event: symbol!("mpv_wait_event"),
            set_wakeup_callback: symbol!("mpv_set_wakeup_callback"),
            error_string: symbol!("mpv_error_string"),
            free: symbol!("mpv_free"),
            render_create: symbol!("mpv_render_context_create"),
            render_set_update_callback: symbol!("mpv_render_context_set_update_callback"),
            render_update: symbol!("mpv_render_context_update"),
            render_render: symbol!("mpv_render_context_render"),
            render_free: symbol!("mpv_render_context_free"),
            _library: library,
        })
    }
}

/// An audio or subtitle track the stream offers.
#[derive(Clone, Debug, Deserialize)]
pub struct Track {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default, rename = "demux-h")]
    pub height: Option<i64>,
    /// For HLS variants: the bitrate the playlist advertises.
    #[serde(default, rename = "hls-bitrate")]
    pub bitrate: Option<i64>,
}

impl Track {
    /// "1080p · 4.8 Mbps" for a video track.
    pub fn quality_label(&self) -> String {
        let height = self.height.map(|height| format!("{height}p"));
        let rate = self
            .bitrate
            .filter(|rate| *rate > 0)
            .map(|rate| format!("{:.1} Mbps", rate as f64 / 1_000_000.0));
        match (height, rate) {
            (Some(height), Some(rate)) => format!("{height} · {rate}"),
            (Some(height), None) => height,
            (None, Some(rate)) => rate,
            (None, None) => format!("Video {}", self.id),
        }
    }

    pub fn label(&self) -> String {
        let language = self.lang.as_deref().map(language_name);
        match (self.title.as_deref().filter(|t| !t.is_empty()), language) {
            (Some(title), Some(language)) if !title.contains(&language) => {
                format!("{language} · {title}")
            }
            (Some(title), _) => title.to_owned(),
            (None, Some(language)) => language,
            (None, None) => format!("Track {}", self.id),
        }
    }
}

fn language_name(code: &str) -> String {
    match code.to_ascii_lowercase().as_str() {
        "en" | "eng" => "English",
        "hi" | "hin" => "Hindi",
        "es" | "spa" => "Spanish",
        "fr" | "fre" | "fra" => "French",
        "de" | "ger" | "deu" => "German",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "ru" | "rus" => "Russian",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "zh" | "chi" | "zho" => "Chinese",
        "ar" | "ara" => "Arabic",
        "ta" | "tam" => "Tamil",
        "te" | "tel" => "Telugu",
        "tr" | "tur" => "Turkish",
        _ => return code.to_owned(),
    }
    .to_owned()
}

/// What the player shows, kept up to date from mpv's property changes.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub buffering: bool,
    pub seeking: bool,
    /// Seconds of media buffered ahead of the position.
    pub buffered: f64,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub loaded: bool,
    pub ended: bool,
    pub error: Option<String>,
    pub tracks: Vec<Track>,
    pub video_size: Option<[f64; 2]>,
    /// The video track picked in the Quality panel; `None` lets mpv choose (the best).
    pub video_choice: Option<i64>,
}

impl State {
    pub fn audio_tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|track| track.kind == "audio")
    }

    pub fn subtitle_tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|track| track.kind == "sub")
    }

    /// The stream's video variants, highest first.
    pub fn video_tracks(&self) -> Vec<&Track> {
        let mut tracks: Vec<&Track> = self
            .tracks
            .iter()
            .filter(|track| track.kind == "video")
            .collect();
        tracks.sort_by_key(|track| {
            std::cmp::Reverse((track.height.unwrap_or(0), track.bitrate.unwrap_or(0)))
        });
        tracks
    }
}

/// How the video fills the player, like the app's resize button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    #[default]
    Fit,
    Fill,
    Stretch,
}

impl Fit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fit => "Fit",
            Self::Fill => "Crop",
            Self::Stretch => "Stretch",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Fit => Self::Fill,
            Self::Fill => Self::Stretch,
            Self::Stretch => Self::Fit,
        }
    }
}

struct Target {
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
    size: [i32; 2],
}

pub struct Mpv {
    api: Api,
    handle: *mut Handle,
    render: *mut RenderContext,
    gl: Arc<glow::Context>,
    target: Option<Target>,
    texture_id: Option<TextureId>,
    /// Kept alive for mpv's callbacks, which repaint the window.
    repaint: *mut egui::Context,
    pub state: State,
    pending_subtitles: Vec<(String, String, String)>,
    fit: Fit,
    rendered_once: bool,
    /// Settings → Subtitles → Off: every stream starts without subtitles.
    subtitles_off: bool,
}

/// While the render context is created, mpv resolves OpenGL functions through this.
struct ProcLoader<'a>(&'a dyn Fn(&CStr) -> *const c_void);

unsafe extern "C" fn get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: `ctx` points at the `ProcLoader` that lives across mpv_render_context_create.
    let loader = unsafe { &*(ctx as *const ProcLoader) };
    (loader.0)(unsafe { CStr::from_ptr(name) }) as *mut c_void
}

unsafe extern "C" fn request_repaint(ctx: *mut c_void) {
    // SAFETY: `ctx` is the boxed egui context owned by `Mpv`, freed only after mpv is gone.
    let ctx = unsafe { &*(ctx as *const egui::Context) };
    ctx.request_repaint();
}

const OBSERVED: [(&str, c_int); 13] = [
    ("time-pos", FORMAT_DOUBLE),
    ("duration", FORMAT_DOUBLE),
    ("pause", FORMAT_FLAG),
    ("paused-for-cache", FORMAT_FLAG),
    ("seeking", FORMAT_FLAG),
    ("demuxer-cache-time", FORMAT_DOUBLE),
    ("volume", FORMAT_DOUBLE),
    ("mute", FORMAT_FLAG),
    ("speed", FORMAT_DOUBLE),
    ("eof-reached", FORMAT_FLAG),
    ("track-list", FORMAT_NONE),
    ("width", FORMAT_INT64),
    ("height", FORMAT_INT64),
];

impl Mpv {
    /// Starts mpv. Call it while the OpenGL loader is available, at app creation.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        let gl = cc
            .gl
            .clone()
            .ok_or("Vortex's player needs OpenGL, which isn't available")?;
        let loader = cc
            .get_proc_address
            .ok_or("Vortex's player needs OpenGL, which isn't available")?;
        let api = Api::load()?;
        // SAFETY: plain libmpv calls on a handle this function owns until it returns `Self`.
        unsafe {
            let handle = (api.create)();
            if handle.is_null() {
                return Err("libmpv could not start".to_owned());
            }
            let set = |name: &str, value: &str| {
                let (name, value) = (cstring(name), cstring(value));
                (api.set_option_string)(handle, name.as_ptr(), value.as_ptr())
            };
            for (name, value) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-safe"),
                // The texture is plain 8-bit RGBA; mpv's dither only adds a pixel pattern.
                ("dither-depth", "no"),
                ("config", "no"),
                ("load-scripts", "no"),
                ("ytdl", "no"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("terminal", "no"),
                ("idle", "yes"),
                ("keep-open", "yes"),
                ("cache", "yes"),
                ("demuxer-max-bytes", "200MiB"),
                ("demuxer-max-back-bytes", "50MiB"),
                ("demuxer-readahead-secs", "60"),
                ("network-timeout", "25"),
                ("user-agent", crate::extractor::BROWSER_USER_AGENT),
                ("alang", "en,eng,hi,hin"),
                ("slang", "en,eng"),
                ("sub-auto", "no"),
                ("sub-font-size", "46"),
                ("sub-border-size", "2.5"),
                ("sub-shadow-offset", "1"),
                ("screenshot-directory", "~~desktop/"),
                ("audio-client-name", "Vortex"),
            ] {
                set(name, value);
            }
            #[cfg(debug_assertions)]
            if let Ok(path) = std::env::var("VORTEX_MPV_LOG") {
                set("log-file", &path);
            }
            let status = (api.initialize)(handle);
            if status < 0 {
                (api.terminate_destroy)(handle);
                return Err(format!(
                    "libmpv could not start: {}",
                    error_text(&api, status)
                ));
            }
            for (index, (name, format)) in OBSERVED.iter().enumerate() {
                let name = cstring(name);
                (api.observe_property)(handle, index as u64 + 1, name.as_ptr(), *format);
            }
            let proc_loader = ProcLoader(loader);
            let mut init = OpenGlInitParams {
                get_proc_address,
                get_proc_address_ctx: &proc_loader as *const ProcLoader as *mut c_void,
            };
            let api_type = cstring("opengl");
            let mut params = [
                RenderParam {
                    kind: RENDER_PARAM_API_TYPE,
                    data: api_type.as_ptr() as *mut c_void,
                },
                RenderParam {
                    kind: RENDER_PARAM_OPENGL_INIT_PARAMS,
                    data: &mut init as *mut OpenGlInitParams as *mut c_void,
                },
                RenderParam {
                    kind: RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let mut render = ptr::null_mut();
            let status = (api.render_create)(&mut render, handle, params.as_mut_ptr());
            if status < 0 {
                (api.terminate_destroy)(handle);
                return Err(format!(
                    "libmpv could not draw with OpenGL: {}",
                    error_text(&api, status)
                ));
            }
            let repaint = Box::into_raw(Box::new(cc.egui_ctx.clone()));
            (api.set_wakeup_callback)(handle, Some(request_repaint), repaint as *mut c_void);
            (api.render_set_update_callback)(render, Some(request_repaint), repaint as *mut c_void);
            Ok(Self {
                api,
                handle,
                render,
                gl,
                target: None,
                texture_id: None,
                repaint,
                state: State {
                    volume: 100.0,
                    speed: 1.0,
                    ..State::default()
                },
                pending_subtitles: Vec::new(),
                fit: Fit::Fit,
                rendered_once: false,
                subtitles_off: false,
            })
        }
    }

    fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args.iter().map(|arg| cstring(arg)).collect();
        let mut pointers: Vec<*const c_char> = owned.iter().map(|arg| arg.as_ptr()).collect();
        pointers.push(ptr::null());
        // SAFETY: a NULL-terminated array of C strings that outlive the call.
        let status = unsafe { (self.api.command)(self.handle, pointers.as_mut_ptr()) };
        if status < 0 {
            Err(error_text(&self.api, status))
        } else {
            Ok(())
        }
    }

    fn set(&self, name: &str, value: &str) {
        let (name, value) = (cstring(name), cstring(value));
        // SAFETY: both strings outlive the call.
        unsafe { (self.api.set_property_string)(self.handle, name.as_ptr(), value.as_ptr()) };
    }

    fn get_string(&self, name: &str) -> Option<String> {
        let name = cstring(name);
        // SAFETY: mpv returns a string it allocated, which is freed with mpv_free.
        unsafe {
            let raw = (self.api.get_property_string)(self.handle, name.as_ptr());
            if raw.is_null() {
                return None;
            }
            let value = CStr::from_ptr(raw).to_string_lossy().into_owned();
            (self.api.free)(raw as *mut c_void);
            Some(value)
        }
    }

    /// Plays `url` from `start` seconds. `subtitles` are (url, title, language) and are added
    /// once the stream has loaded.
    pub fn load(&mut self, url: &str, start: f64, subtitles: Vec<(String, String, String)>) {
        self.state = State {
            volume: self.state.volume,
            muted: self.state.muted,
            speed: self.state.speed,
            ..State::default()
        };
        self.rendered_once = false;
        self.pending_subtitles = subtitles;
        self.set(
            "start",
            &if start > 1.0 {
                format!("{start:.1}")
            } else {
                "none".to_owned()
            },
        );
        self.set("pause", "no");
        self.set("sid", if self.subtitles_off { "no" } else { "auto" });
        if let Err(error) = self.command(&["loadfile", url, "replace"]) {
            self.state.error = Some(error);
        }
    }

    /// The viewer's subtitle size and preferred subtitle and audio languages (mpv language
    /// lists such as "en,eng"); no subtitle language turns subtitles off by default.
    pub fn apply_preferences(
        &mut self,
        subtitle_size: u32,
        subtitle_languages: Option<&str>,
        audio_languages: &str,
    ) {
        self.set("sub-font-size", &subtitle_size.to_string());
        self.subtitles_off = subtitle_languages.is_none();
        if let Some(languages) = subtitle_languages {
            self.set("slang", languages);
        }
        self.set("alang", audio_languages);
    }

    pub fn stop(&mut self) {
        let _ = self.command(&["stop"]);
        self.state = State {
            volume: self.state.volume,
            muted: self.state.muted,
            speed: self.state.speed,
            ..State::default()
        };
        self.pending_subtitles.clear();
        self.rendered_once = false;
    }

    pub fn toggle_pause(&mut self) {
        if self.state.ended {
            self.seek_to(0.0);
            self.set("pause", "no");
        } else {
            self.set("pause", if self.state.paused { "no" } else { "yes" });
        }
    }

    pub fn seek_by(&mut self, seconds: f64) {
        let _ = self.command(&["seek", &format!("{seconds:.1}"), "relative+exact"]);
    }

    pub fn seek_to(&mut self, seconds: f64) {
        self.state.position = seconds;
        let _ = self.command(&["seek", &format!("{seconds:.2}"), "absolute"]);
    }

    pub fn set_volume(&mut self, volume: f64) {
        self.state.volume = volume.clamp(0.0, 130.0);
        self.set("volume", &format!("{:.0}", self.state.volume));
        if self.state.muted && volume > 0.0 {
            self.set("mute", "no");
        }
    }

    pub fn toggle_mute(&mut self) {
        self.set("mute", if self.state.muted { "no" } else { "yes" });
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.set("speed", &format!("{speed:.2}"));
    }

    /// Plays video track `id`, or lets mpv pick the best one again.
    pub fn select_video(&mut self, id: Option<i64>) {
        self.state.video_choice = id;
        self.set(
            "vid",
            &id.map_or_else(|| "auto".to_owned(), |id| id.to_string()),
        );
    }

    pub fn select_audio(&mut self, id: i64) {
        self.set("aid", &id.to_string());
    }

    /// Shows subtitle track `id`, or none.
    pub fn select_subtitle(&mut self, id: Option<i64>) {
        self.set(
            "sid",
            &id.map_or_else(|| "no".to_owned(), |id| id.to_string()),
        );
    }

    pub fn fit(&self) -> Fit {
        self.fit
    }

    pub fn set_fit(&mut self, fit: Fit) {
        self.fit = fit;
        let (panscan, keepaspect) = match fit {
            Fit::Fit => ("0", "yes"),
            Fit::Fill => ("1", "yes"),
            Fit::Stretch => ("0", "no"),
        };
        self.set("panscan", panscan);
        self.set("keepaspect", keepaspect);
    }

    /// Reads every pending mpv event into [`State`]. Returns true when something changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            // SAFETY: mpv owns the event until the next wait_event call on this handle.
            let event = unsafe { &*(self.api.wait_event)(self.handle, 0.0) };
            match event.event_id {
                EVENT_NONE => break,
                EVENT_SHUTDOWN => break,
                EVENT_FILE_LOADED => {
                    self.state.loaded = true;
                    self.state.error = None;
                    for (url, title, language) in std::mem::take(&mut self.pending_subtitles) {
                        let _ = self.command(&["sub-add", &url, "auto", &title, &language]);
                    }
                    // `sub-add … auto` must not switch subtitles on by itself.
                    self.refresh_tracks();
                }
                EVENT_PLAYBACK_RESTART => self.state.buffering = false,
                EVENT_END_FILE if !event.data.is_null() => {
                    // SAFETY: END_FILE carries an mpv_event_end_file.
                    let end = unsafe { &*(event.data as *const EventEndFile) };
                    if end.reason == END_FILE_ERROR {
                        self.state.error = Some(error_text(&self.api, end.error));
                    }
                }
                EVENT_PROPERTY_CHANGE if !event.data.is_null() => {
                    // SAFETY: PROPERTY_CHANGE carries an mpv_event_property.
                    let property = unsafe { &*(event.data as *const EventProperty) };
                    self.apply(event.reply_userdata, property);
                }
                _ => {}
            }
            changed = true;
        }
        changed
    }

    fn apply(&mut self, id: u64, property: &EventProperty) {
        let Some((name, _)) = OBSERVED.get(id.wrapping_sub(1) as usize) else {
            return;
        };
        let null = property.data.is_null();
        // SAFETY: the format says what `data` points at.
        let double = (!null && property.format == FORMAT_DOUBLE)
            .then(|| unsafe { *(property.data as *const f64) });
        let flag = (!null && property.format == FORMAT_FLAG)
            .then(|| unsafe { *(property.data as *const c_int) } != 0);
        let int = (!null && property.format == FORMAT_INT64)
            .then(|| unsafe { *(property.data as *const i64) });
        match *name {
            "time-pos" => self.state.position = double.unwrap_or(0.0),
            "duration" => self.state.duration = double.unwrap_or(0.0),
            "pause" => self.state.paused = flag.unwrap_or(false),
            "paused-for-cache" => self.state.buffering = flag.unwrap_or(false),
            "seeking" => self.state.seeking = flag.unwrap_or(false),
            "demuxer-cache-time" => self.state.buffered = double.unwrap_or(0.0),
            "volume" => self.state.volume = double.unwrap_or(100.0),
            "mute" => self.state.muted = flag.unwrap_or(false),
            "speed" => self.state.speed = double.unwrap_or(1.0),
            "eof-reached" => self.state.ended = flag.unwrap_or(false),
            "track-list" => self.refresh_tracks(),
            "width" | "height" => {
                let value = int.unwrap_or(0) as f64;
                let size = self.state.video_size.get_or_insert([0.0, 0.0]);
                size[usize::from(*name == "height")] = value;
            }
            _ => {}
        }
    }

    fn refresh_tracks(&mut self) {
        self.state.tracks = self
            .get_string("track-list")
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
    }

    /// Registers the texture mpv draws into. Call once per frame before the UI.
    pub fn prepare(&mut self, frame: &mut eframe::Frame) {
        if self.texture_id.is_some() {
            return;
        }
        // SAFETY: plain GL object creation on eframe's current context.
        unsafe {
            let Ok(texture) = self.gl.create_texture() else {
                return;
            };
            let Ok(framebuffer) = self.gl.create_framebuffer() else {
                self.gl.delete_texture(texture);
                return;
            };
            self.allocate(texture, framebuffer, [16, 16]);
            self.target = Some(Target {
                framebuffer,
                texture,
                size: [16, 16],
            });
            self.texture_id = Some(frame.register_native_glow_texture(texture));
        }
    }

    /// Gives `texture` room for `size` and attaches it to `framebuffer`.
    unsafe fn allocate(
        &self,
        texture: glow::Texture,
        framebuffer: glow::Framebuffer,
        size: [i32; 2],
    ) {
        let gl = &self.gl;
        // SAFETY: called with objects this player created, on the current context.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                size[0],
                size[1],
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            for (parameter, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, value as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    /// Puts back the GL state libmpv may leave behind, so egui draws as usual.
    unsafe fn reset_gl_state(&self) {
        let gl = &self.gl;
        // SAFETY: plain state resets on the current context.
        unsafe {
            for unit in 0..8 {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_sampler(unit, None);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
        }
    }

    /// Draws the current video frame into `rect`, on black.
    pub fn paint(&mut self, ui: &Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0, Color32::BLACK);
        let Some(texture_id) = self.texture_id else {
            return;
        };
        let scale = ui.ctx().pixels_per_point();
        let size = [
            (rect.width() * scale).round().max(16.0) as i32,
            (rect.height() * scale).round().max(16.0) as i32,
        ];
        // SAFETY: render calls on eframe's current GL context, into this player's framebuffer.
        unsafe {
            let flags = (self.api.render_update)(self.render);
            let Some(target) = self.target.as_mut() else {
                return;
            };
            let resized = target.size != size;
            if resized {
                let (texture, framebuffer) = (target.texture, target.framebuffer);
                target.size = size;
                self.allocate(texture, framebuffer, size);
            }
            let target = self.target.as_ref().expect("target");
            if flags & RENDER_UPDATE_FRAME != 0 || resized {
                let mut fbo = OpenGlFbo {
                    fbo: target.framebuffer.0.get() as c_int,
                    w: size[0],
                    h: size[1],
                    internal_format: glow::RGBA8 as c_int,
                };
                let mut flip: c_int = 0;
                let mut params = [
                    RenderParam {
                        kind: RENDER_PARAM_OPENGL_FBO,
                        data: &mut fbo as *mut OpenGlFbo as *mut c_void,
                    },
                    RenderParam {
                        kind: RENDER_PARAM_FLIP_Y,
                        data: &mut flip as *mut c_int as *mut c_void,
                    },
                    RenderParam {
                        kind: RENDER_PARAM_INVALID,
                        data: ptr::null_mut(),
                    },
                ];
                (self.api.render_render)(self.render, params.as_mut_ptr());
                self.reset_gl_state();
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                self.rendered_once = true;
            }
        }
        if self.rendered_once && self.state.loaded {
            // With FLIP_Y off, mpv writes the top row first, which is how egui samples.
            ui.painter().image(
                texture_id,
                rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // SAFETY: the render context goes first, then the handle, then the callback data.
        unsafe {
            (self.api.render_free)(self.render);
            (self.api.terminate_destroy)(self.handle);
            drop(Box::from_raw(self.repaint));
            if let Some(target) = self.target.take() {
                self.gl.delete_framebuffer(target.framebuffer);
            }
        }
    }
}

fn cstring(value: &str) -> CString {
    CString::new(value.replace('\0', "")).expect("no NUL bytes")
}

fn error_text(api: &Api, code: c_int) -> String {
    // SAFETY: mpv_error_string returns a static string for any code.
    let raw = unsafe { (api.error_string)(code) };
    if raw.is_null() {
        return format!("error {code}");
    }
    let text = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    match text.as_str() {
        "loading failed" | "unrecognized file format" => "The stream couldn't be opened".to_owned(),
        "no audio or video data played" => "The stream had nothing to play".to_owned(),
        _ => {
            let mut text = text;
            if let Some(first) = text.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            text
        }
    }
}

/// Formats seconds as the app does: `1:02:03` or `4:05`.
pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.4), "1:05");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(-4.0), "0:00");
    }

    #[test]
    fn track_labels() {
        let track = |title: Option<&str>, lang: Option<&str>| Track {
            id: 2,
            kind: "audio".to_owned(),
            title: title.map(str::to_owned),
            lang: lang.map(str::to_owned),
            selected: false,
            external: false,
            codec: None,
            height: None,
            bitrate: None,
        };
        assert_eq!(track(None, Some("hin")).label(), "Hindi");
        assert_eq!(
            track(Some("Commentary"), Some("eng")).label(),
            "English · Commentary"
        );
        assert_eq!(track(Some("English"), Some("en")).label(), "English");
        assert_eq!(track(None, None).label(), "Track 2");
    }

    #[test]
    fn track_list_json() {
        let json = r#"[{"id":1,"type":"video","selected":true},
            {"id":1,"type":"audio","lang":"eng","selected":true,"codec":"aac"},
            {"id":1,"type":"sub","title":"English","external":true}]"#;
        let tracks: Vec<Track> = serde_json::from_str(json).unwrap();
        let state = State {
            tracks,
            ..State::default()
        };
        assert_eq!(state.audio_tracks().count(), 1);
        assert_eq!(state.subtitle_tracks().next().unwrap().label(), "English");
    }
}
