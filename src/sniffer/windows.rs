//! The hidden WebView2 view that plays an embed page and watches its requests.

use std::{
    cell::RefCell,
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
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR, w};
use wry::{
    NewWindowResponse, PermissionResponse, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

use super::{Captured, Job, is_stream_url, rank, shield};

/// After the first stream, how long a better one (a master playlist) may still arrive.
const SETTLE: Duration = Duration::from_millis(700);

/// Clicks the player now and then: some only fetch their stream once playback starts.
const NUDGE_SCRIPT: &str = r#"(() => {
  const tap = () => {
    for (const video of document.querySelectorAll('video')) {
      video.muted = true;
      const playing = video.play && video.play();
      if (playing && playing.catch) playing.catch(() => {});
    }
    const button = document.querySelector(
      '.vjs-big-play-button, .jw-icon-display, .plyr__control--overlaid, [aria-label="Play"], button.play, #play');
    if (button) button.click();
  };
  setTimeout(tap, 1200);
  setInterval(tap, 2500);
})();"#;

thread_local! {
    static ENVIRONMENT: RefCell<Option<Result<ICoreWebView2Environment, String>>> =
        const { RefCell::new(None) };
    static STARTED: RefCell<bool> = const { RefCell::new(false) };
}

/// The WebView2 runtime, created once, muted, with autoplay allowed.
fn environment(ctx: &egui::Context) -> Option<Result<ICoreWebView2Environment, String>> {
    let first = STARTED.with_borrow_mut(|started| !std::mem::replace(started, true));
    if first {
        let ctx = ctx.clone();
        // SAFETY: plain COM calls on the UI thread; the callback runs on this thread too.
        let started = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let data = eframe::storage_dir(crate::APP_ID)
                .map(|path| HSTRING::from(path.join("sniffer").as_path()))
                .unwrap_or_default();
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
                        let result = status.map_err(|error| error.to_string()).and_then(|_| {
                            environment.ok_or_else(|| "WebView2 is not available.".to_owned())
                        });
                        ENVIRONMENT.with_borrow_mut(|slot| *slot = Some(result));
                        ctx.request_repaint();
                        Ok(())
                    },
                )),
            )
        };
        if let Err(error) = started {
            ENVIRONMENT.with_borrow_mut(|slot| *slot = Some(Err(error.to_string())));
        }
    }
    ENVIRONMENT.with_borrow(Clone::clone)
}

pub struct Active {
    // Dropping the view closes the page.
    _webview: WebView,
    job: Job,
    started: Instant,
    found: Rc<RefCell<Vec<Captured>>>,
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
        let built = WebViewBuilder::new()
            .with_environment(environment.clone())
            // Off-screen but "visible", so the page plays as it would in a tab.
            .with_bounds(wry::Rect {
                position: wry::dpi::LogicalPosition::new(-5000.0, -5000.0).into(),
                size: wry::dpi::LogicalSize::new(960.0, 540.0).into(),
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
        if let Err(error) = watch(&webview, &environment, Rc::clone(&found), ctx.clone()) {
            log::warn(&format!("Couldn't watch the Server 2 page: {error}"));
        }
        Ok(Some(Self {
            _webview: webview,
            job,
            started: Instant::now(),
            found,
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
        if let Some(best) = best {
            let first = *self.first_seen.get_or_insert_with(Instant::now);
            if rank(&best.url) == 0 || first.elapsed() >= SETTLE {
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
                if cfg!(debug_assertions) && std::env::var_os("VORTEX_DEBUG_SNIFF_LOG").is_some() {
                    eprintln!("[sniff] request {}", uri.chars().take(160).collect::<String>());
                }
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
