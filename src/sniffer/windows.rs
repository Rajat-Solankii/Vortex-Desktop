//! The hidden WebView2 view that plays an embed page and watches its requests.

use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use eframe::egui;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2_22, ICoreWebView2Environment,
        ICoreWebView2EnvironmentOptions,
    },
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn},
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
    UI::WindowsAndMessaging::{HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos},
};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR, w};
use wry::{
    NewWindowResponse, PermissionResponse, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

use super::{Captured, Job, is_stream_url, is_subtitle_url, rank, shield};

/// After the first stream, how long a better one (a master playlist) may still arrive.
const SETTLE: Duration = Duration::from_millis(700);
/// `ERROR_BUSY` (`0x800700AA`) from WebView2 when another process or run holds the data folder.
const ERROR_BUSY: windows_core::HRESULT = windows_core::HRESULT(0x8007_00AA_u32 as i32);
const MAX_ENV_ATTEMPTS: usize = 4;

/// Clicks the player now and then: some only fetch their stream once playback starts.
const NUDGE_SCRIPT: &str = r#"(() => {
  const tap = () => {
    for (const video of document.querySelectorAll('video')) {
      if (video.currentSrc || video.src) {
        video.muted = true;
        const playing = video.play && video.play();
        if (playing && playing.catch) playing.catch(() => {});
      }
    }
    const button = document.querySelector(
      '.vjs-big-play-button, .jw-icon-display, .plyr__control--overlaid, button.relative.z-10, [aria-label="Play"], [aria-label="Play video"], button[title="Play"], button.play, #play');
    if (button) button.click();
  };
  setTimeout(tap, 800);
  setInterval(tap, 1500);
})();"#;

#[derive(Default)]
struct EnvState {
    result: Option<Result<ICoreWebView2Environment, String>>,
    pending: bool,
    attempt: usize,
    cleaned_stale: bool,
}

thread_local! {
    static ENVIRONMENT: RefCell<EnvState> = RefCell::new(EnvState::default());
}

fn sniffer_root() -> PathBuf {
    eframe::storage_dir(&crate::app_id())
        .map(|path| path.join("sniffer"))
        .unwrap_or_else(|| std::env::temp_dir().join("vortex-sniffer"))
}

fn remove_stale_runs(root: &std::path::Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // Remove previous per-run data folders (and legacy shared EBWebView) if no process locks them.
        if (name.starts_with("run-") || name == "EBWebView") && path.is_dir() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// The WebView2 runtime, created once per process in a dedicated per-run folder so concurrent
/// launches or lingering browser processes do not trigger `0x800700AA` ("resource in use").
fn environment(ctx: &egui::Context) -> Option<Result<ICoreWebView2Environment, String>> {
    let (cached, start_attempt) = ENVIRONMENT.with_borrow_mut(|state| {
        if let Some(Ok(env)) = &state.result {
            return (Some(Ok(env.clone())), None);
        }
        if state.pending {
            return (None, None);
        }
        if let Some(Err(error)) = &state.result {
            return (Some(Err(error.clone())), None);
        }
        if !state.cleaned_stale {
            state.cleaned_stale = true;
            remove_stale_runs(&sniffer_root());
        }
        state.pending = true;
        state.attempt += 1;
        (None, Some(state.attempt))
    });
    if cached.is_some() {
        return cached;
    }
    let attempt = start_attempt?;
    let data_dir = sniffer_root().join(format!("run-{}-{attempt}", std::process::id()));
    let _ = fs::create_dir_all(&data_dir);
    let data = HSTRING::from(data_dir.as_path());
    let cb_ctx = ctx.clone();
    // SAFETY: plain COM calls on the UI thread; the callback runs on this thread too.
    let started = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let options = CoreWebView2EnvironmentOptions::default();
        options.set_additional_browser_arguments(
            "--mute-audio --autoplay-policy=no-user-gesture-required \
             --disable-features=msWebOOUI,msPdfOOUI"
                .to_owned(),
        );
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &data,
            &ICoreWebView2EnvironmentOptions::from(options),
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                move |status, environment| {
                    let retry = status
                        .as_ref()
                        .err()
                        .is_some_and(|err| err.code() == ERROR_BUSY)
                        && attempt < MAX_ENV_ATTEMPTS;
                    ENVIRONMENT.with_borrow_mut(|state| {
                        state.pending = false;
                        if retry {
                            state.result = None;
                        } else {
                            let result = status.map_err(|error| error.to_string()).and_then(|_| {
                                environment.ok_or_else(|| "WebView2 is not available.".to_owned())
                            });
                            state.result = Some(result);
                        }
                    });
                    cb_ctx.request_repaint();
                    Ok(())
                },
            )),
        )
    };
    if let Err(error) = started {
        let retry = error.code() == ERROR_BUSY && attempt < MAX_ENV_ATTEMPTS;
        ENVIRONMENT.with_borrow_mut(|state| {
            state.pending = false;
            if retry {
                state.result = None;
            } else {
                state.result = Some(Err(error.to_string()));
            }
        });
        ctx.request_repaint();
    }
    ENVIRONMENT.with_borrow(|state| state.result.clone())
}

/// Clips the child WebView2 window to 1x1 pixel inside the client area and sends it to the bottom
/// of the Z-order so it stays invisible while WebView2 still treats the page as visible.
fn conceal_within_client(webview: &WebView) {
    let mut window = HWND::default();
    // SAFETY: plain Win32/WebView2 calls on the UI thread owning the controller.
    unsafe {
        if webview.controller().ParentWindow(&mut window).is_err() || window.is_invalid() {
            return;
        }
        let _ = SetWindowPos(
            window,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let region = CreateRectRgn(0, 0, 1, 1);
        if !region.is_invalid() && SetWindowRgn(window, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
}

pub struct Active {
    // Dropping the view closes the page.
    _webview: WebView,
    job: Job,
    started: Instant,
    found: Rc<RefCell<Vec<Captured>>>,
    subtitles: Rc<RefCell<Vec<String>>>,
    first_seen: Option<Instant>,
}

impl Active {
    /// Opens the job's page. Gives the job back when the runtime isn't ready yet, and `None`
    /// when the job was answered (as a failure) without a page.
    pub fn start(
        job: Job,
        frame: &eframe::Frame,
        ctx: &egui::Context,
    ) -> Result<Option<Self>, Job> {
        let environment = match environment(ctx) {
            None => return Err(job),
            Some(Ok(environment)) => environment,
            Some(Err(error)) => {
                log::warn(&format!("Server 2 needs WebView2: {error}"));
                let _ = job.reply.send(None);
                return Ok(None);
            }
        };
        let found = Rc::new(RefCell::new(Vec::new()));
        let subtitles = Rc::new(RefCell::new(Vec::new()));
        let built = WebViewBuilder::new()
            .with_environment(environment.clone())
            // Keep inside the window's client area so Chromium treats the page as visible and
            // starts its player/provider queue, while `conceal_within_client` clips it to 1x1 px.
            .with_bounds(wry::Rect {
                position: wry::dpi::LogicalPosition::new(0.0, 0.0).into(),
                size: wry::dpi::LogicalSize::new(320.0, 180.0).into(),
            })
            .with_visible(true)
            .with_focused(false)
            .with_autoplay(true)
            .with_navigation_handler(|url| shield::allows_navigation(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| PermissionResponse::Deny)
            .with_initialization_script_for_main_only(shield::PAGE_SCRIPT, false)
            .with_initialization_script_for_main_only(NUDGE_SCRIPT, false)
            .with_url(&job.embed_url)
            .build_as_child(frame);
        let webview = match built {
            Ok(webview) => webview,
            Err(error) => {
                log::warn(&format!("Couldn't open the Server 2 page: {error}"));
                let _ = job.reply.send(None);
                return Ok(None);
            }
        };
        conceal_within_client(&webview);
        if let Err(error) = watch(
            &webview,
            &environment,
            Rc::clone(&found),
            Rc::clone(&subtitles),
            ctx.clone(),
        ) {
            log::warn(&format!("Couldn't watch the Server 2 page: {error}"));
        }
        Ok(Some(Self {
            _webview: webview,
            job,
            started: Instant::now(),
            found,
            subtitles,
            first_seen: None,
        }))
    }

    /// Checks on the page; true once the job is answered and the view can go.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let best = {
            let found = self.found.borrow();
            found
                .iter()
                .min_by_key(|captured| rank(&captured.url))
                .cloned()
        };
        if let Some(mut best) = best {
            let first = *self.first_seen.get_or_insert_with(Instant::now);
            if rank(&best.url) == 0 || first.elapsed() >= SETTLE {
                best.subtitles = self.subtitles.borrow().clone();
                let _ = self.job.reply.send(Some(best));
                return true;
            }
        } else if self.started.elapsed() >= self.job.timeout {
            let _ = self.job.reply.send(None);
            return true;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        false
    }
}

/// Sees every request from every frame: blocks ads and records streams.
fn watch(
    webview: &WebView,
    environment: &ICoreWebView2Environment,
    found: Rc<RefCell<Vec<Captured>>>,
    subtitles: Rc<RefCell<Vec<String>>>,
    ctx: egui::Context,
) -> windows_core::Result<()> {
    let core = webview.webview();
    let environment = environment.clone();
    // SAFETY: WebView2 calls the handler on this (the UI) thread while the view lives.
    unsafe {
        if let Ok(core) = core.cast::<ICoreWebView2_22>() {
            core.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        } else {
            core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        }
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let request = args.Request()?;
                let mut uri = PWSTR::null();
                request.Uri(&mut uri)?;
                let uri = take_pwstr(uri);
                if shield::blocks_request(&uri) {
                    let response = environment.CreateWebResourceResponse(
                        None,
                        403,
                        w!("Blocked by Vortex Shield"),
                        w!("Content-Length: 0\r\n"),
                    )?;
                    args.SetResponse(&response)?;
                    return Ok(());
                }
                if is_subtitle_url(&uri) {
                    let mut subs = subtitles.borrow_mut();
                    if !subs.contains(&uri) {
                        subs.push(uri);
                    }
                    return Ok(());
                }
                if is_stream_url(&uri) {
                    let headers = request.Headers()?;
                    let mut kept = Vec::new();
                    for name in ["Referer", "Origin", "User-Agent", "Cookie"] {
                        let mut value = PWSTR::null();
                        if headers.GetHeader(&HSTRING::from(name), &mut value).is_ok() {
                            let value = take_pwstr(value);
                            if !value.is_empty() {
                                kept.push((name.to_owned(), value));
                            }
                        }
                    }
                    found.borrow_mut().push(Captured {
                        url: uri,
                        headers: kept,
                        subtitles: Vec::new(),
                    });
                    ctx.request_repaint();
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

mod log {
    pub fn warn(message: &str) {
        eprintln!("[sniffer] {message}");
    }
}
