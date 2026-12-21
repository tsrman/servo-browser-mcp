//! Servo embed backend — one process-wide cookie jar (single-agent by design).
//!
//! Redirects are checked after load (and via `NavigationRequest` when the URL is
//! known before commit). This is not CDP `Fetch.enable`.

use super::{
    A11yNode, BackendKind, BrowserBackend, NavigateResult, PersistedCookie, Snapshot, TabInfo,
};
use crate::error::{KovaxError, Result};
use crate::policy::PolicyGuard;
use async_trait::async_trait;
use dpi::PhysicalSize;
#[cfg(not(all(target_os = "linux", target_env = "musl")))]
use servo::SoftwareRenderingContext;
use servo::{
    EventLoopWaker, JSValue, LoadStatus, NavigationRequest, Opts, Preferences, RenderingContext,
    Servo, ServoBuilder, WebView, WebViewBuilder, WebViewDelegate,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex as StdMutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use url::Url;
use uuid::Uuid;

const LOOP_BUDGET: Duration = Duration::from_secs(60);

type ScreenshotSlot = Rc<RefCell<Option<std::result::Result<Vec<u8>, String>>>>;
type JsEvalSlot = Rc<RefCell<Option<std::result::Result<JSValue, String>>>>;

/// Servo global options can only be initialized once per process.
struct ServoSlot {
    tx: mpsc::UnboundedSender<Cmd>,
    thread: thread::JoinHandle<()>,
}

static SERVO_TX: OnceLock<std::result::Result<ServoSlot, String>> = OnceLock::new();

#[derive(Default)]
struct WakeFlag {
    flag: StdMutex<bool>,
    cv: Condvar,
}

impl WakeFlag {
    fn wait_and_take(&self, timeout: Duration) -> bool {
        let mut guard = self.flag.lock().unwrap_or_else(PoisonError::into_inner);
        if !*guard {
            let (next, _) = self
                .cv
                .wait_timeout(guard, timeout)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next;
        }
        std::mem::replace(&mut *guard, false)
    }

    fn signal(&self) {
        *self.flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.cv.notify_all();
    }
}

#[derive(Clone)]
struct FlagWaker(Arc<WakeFlag>);

impl EventLoopWaker for FlagWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.signal();
    }
}

struct TabState {
    webview: WebView,
    delegate: Rc<TabDelegate>,
    url: String,
    title: String,
    /// Last visible-element roles/names for fill checks (ref eN → role).
    roles: HashMap<String, String>,
}

struct TabDelegate {
    load_status: Cell<LoadStatus>,
    url: RefCell<String>,
    title: RefCell<String>,
}

impl TabDelegate {
    fn new() -> Self {
        Self {
            load_status: Cell::new(LoadStatus::Complete),
            url: RefCell::new("about:blank".into()),
            title: RefCell::new(String::new()),
        }
    }
}

impl WebViewDelegate for TabDelegate {
    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        self.load_status.set(status);
    }

    fn notify_url_changed(&self, _webview: WebView, url: Url) {
        *self.url.borrow_mut() = url.to_string();
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        *self.title.borrow_mut() = title.unwrap_or_default();
    }

    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_navigation(&self, _webview: WebView, _request: NavigationRequest) {
        // Unhandled NavigationRequest is allowed by Servo. PolicyGuard runs
        // before load (MCP) and again on the final URL after load.
    }
}

enum Cmd {
    Navigate {
        tab_id: String,
        url: String,
        resp: oneshot::Sender<Result<NavigateResult>>,
    },
    Snapshot {
        tab_id: String,
        resp: oneshot::Sender<Result<Snapshot>>,
    },
    Markdown {
        tab_id: String,
        resp: oneshot::Sender<Result<String>>,
    },
    Click {
        tab_id: String,
        ref_id: String,
        resp: oneshot::Sender<Result<()>>,
    },
    Fill {
        tab_id: String,
        ref_id: String,
        text: String,
        resp: oneshot::Sender<Result<()>>,
    },
    Back {
        tab_id: String,
        resp: oneshot::Sender<Result<NavigateResult>>,
    },
    Forward {
        tab_id: String,
        resp: oneshot::Sender<Result<NavigateResult>>,
    },
    Reload {
        tab_id: String,
        resp: oneshot::Sender<Result<NavigateResult>>,
    },
    Scroll {
        tab_id: String,
        direction: String,
        amount: Option<i64>,
        resp: oneshot::Sender<Result<()>>,
    },
    Hover {
        tab_id: String,
        ref_id: String,
        resp: oneshot::Sender<Result<()>>,
    },
    SelectOption {
        tab_id: String,
        ref_id: String,
        value: String,
        resp: oneshot::Sender<Result<()>>,
    },
    PressKey {
        tab_id: String,
        key: String,
        ref_id: Option<String>,
        resp: oneshot::Sender<Result<()>>,
    },
    CreateTab {
        url: Option<String>,
        resp: oneshot::Sender<Result<TabInfo>>,
    },
    CloseTab {
        tab_id: String,
        resp: oneshot::Sender<Result<()>>,
    },
    ListTabs {
        resp: oneshot::Sender<Result<Vec<TabInfo>>>,
    },
    FocusTab {
        tab_id: String,
        resp: oneshot::Sender<Result<TabInfo>>,
    },
    Screenshot {
        tab_id: String,
        resp: oneshot::Sender<Result<Vec<u8>>>,
    },
    GetCookies {
        tab_id: String,
        resp: oneshot::Sender<Result<Vec<PersistedCookie>>>,
    },
    SetCookies {
        tab_id: String,
        cookies: Vec<PersistedCookie>,
        resp: oneshot::Sender<Result<()>>,
    },
    ClearCookies {
        tab_id: String,
        resp: oneshot::Sender<Result<()>>,
    },
    EvaluateJs {
        tab_id: String,
        script: String,
        resp: oneshot::Sender<Result<serde_json::Value>>,
    },
    Health {
        resp: oneshot::Sender<Result<()>>,
    },
    Shutdown {
        resp: oneshot::Sender<Result<()>>,
    },
}

pub struct ServoBackend {
    tx: mpsc::UnboundedSender<Cmd>,
    policy: Arc<PolicyGuard>,
}

impl ServoBackend {
    pub fn new(policy: Arc<PolicyGuard>) -> Result<Self> {
        Self::with_certificate_path(policy, None)
    }

    pub fn with_certificate_path(
        policy: Arc<PolicyGuard>,
        certificate_path: Option<String>,
    ) -> Result<Self> {
        let tx = SERVO_TX
            .get_or_init(|| {
                let (tx, rx) = mpsc::unbounded_channel::<Cmd>();
                let wake = Arc::new(WakeFlag::default());
                let wake_thread = wake.clone();
                match thread::Builder::new()
                    .name("kovax-servo".into())
                    .spawn(move || servo_thread(rx, wake_thread, certificate_path))
                {
                    Ok(thread) => Ok(ServoSlot { tx, thread }),
                    Err(e) => Err(format!("failed to start Servo thread: {e}")),
                }
            })
            .as_ref()
            .map_err(|e| KovaxError::Backend(e.clone()))?
            .tx
            .clone();

        Ok(Self { tx, policy })
    }

    async fn send<T>(&self, build: impl FnOnce(oneshot::Sender<Result<T>>) -> Cmd) -> Result<T> {
        let (resp_tx, resp_rx) = oneshot::channel();
        self.tx
            .send(build(resp_tx))
            .map_err(|_| KovaxError::Backend("Servo thread stopped".into()))?;
        resp_rx
            .await
            .map_err(|_| KovaxError::Backend("Servo thread dropped response".into()))?
    }

    /// Post-load policy check shared by navigate/back/forward/reload. On a
    /// denied final URL the tab is sent to `about:blank` and the error returned.
    async fn post_nav_check(&self, tab_id: &str, result: NavigateResult) -> Result<NavigateResult> {
        if let Err(err) = self.policy.check_navigation_resolved(&result.url).await {
            let _ = self
                .send(|resp| Cmd::Navigate {
                    tab_id: tab_id.into(),
                    url: "about:blank".into(),
                    resp,
                })
                .await;
            return Err(err);
        }
        Ok(result)
    }
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
struct SwglRenderingContext {
    gl: Rc<super::swgl_gl::SwglGl>,
    size: Cell<PhysicalSize<u32>>,
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
impl SwglRenderingContext {
    fn new(size: PhysicalSize<u32>) -> std::result::Result<Self, String> {
        if size.width == 0 || size.height == 0 {
            return Err(format!(
                "invalid SwglRenderingContext size: {}x{}",
                size.width, size.height
            ));
        }
        let gl = super::swgl_gl::SwglGl::create();
        gl.make_current();
        gl.init_default_framebuffer(
            0,
            0,
            size.width as i32,
            size.height as i32,
            0,
            std::ptr::null_mut(),
        );
        Ok(Self {
            gl: Rc::new(gl),
            size: Cell::new(size),
        })
    }
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
impl RenderingContext for SwglRenderingContext {
    fn prepare_for_rendering(&self) {
        gleam::gl::Gl::bind_framebuffer(&*self.gl, gleam::gl::FRAMEBUFFER, 0);
    }

    fn read_to_image(&self, source_rectangle: servo::DeviceIntRect) -> Option<servo::RgbaImage> {
        if source_rectangle.width() <= 0 || source_rectangle.height() <= 0 {
            return None;
        }
        self.gl.make_current();
        self.gl.resolve_framebuffer(0);
        gleam::gl::Gl::bind_framebuffer(&*self.gl, gleam::gl::FRAMEBUFFER, 0);
        gleam::gl::Gl::bind_vertex_array(&*self.gl, 0);
        let mut pixels = gleam::gl::Gl::read_pixels(
            &*self.gl,
            source_rectangle.min.x,
            source_rectangle.min.y,
            source_rectangle.width(),
            source_rectangle.height(),
            gleam::gl::RGBA,
            gleam::gl::UNSIGNED_BYTE,
        );
        let gl_error = gleam::gl::Gl::get_error(&*self.gl);
        if gl_error != gleam::gl::NO_ERROR {
            tracing::warn!("SWGL error code 0x{gl_error:x} set after read_pixels");
        }
        let rect = source_rectangle.to_usize();
        let stride = rect.width() * 4;
        let height = rect.height();
        for y in 0..height / 2 {
            let (top, bottom) = pixels.split_at_mut((height - y - 1) * stride);
            top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
        }
        servo::RgbaImage::from_raw(rect.width() as u32, height as u32, pixels)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        assert!(
            size.width > 0 && size.height > 0,
            "Dimensions must be at least 1x1, got {size:?}",
        );
        if self.size.get() == size {
            return;
        }
        self.size.set(size);
        self.gl.make_current();
        self.gl.init_default_framebuffer(
            0,
            0,
            size.width as i32,
            size.height as i32,
            0,
            std::ptr::null_mut(),
        );
    }

    fn present(&self) {
        self.gl.make_current();
        self.gl.resolve_framebuffer(0);
    }

    fn make_current(&self) -> std::result::Result<(), surfman::Error> {
        self.gl.make_current();
        Ok(())
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.gl.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        unreachable!("SwglRenderingContext uses gleam_gl_api only")
    }
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
fn create_rendering_context(
    size: PhysicalSize<u32>,
) -> std::result::Result<Rc<dyn RenderingContext>, String> {
    SwglRenderingContext::new(size).map(|c| Rc::new(c) as Rc<dyn RenderingContext>)
}

#[cfg(not(all(target_os = "linux", target_env = "musl")))]
fn create_rendering_context(
    size: PhysicalSize<u32>,
) -> std::result::Result<Rc<dyn RenderingContext>, String> {
    SoftwareRenderingContext::new(size)
        .map(|c| Rc::new(c) as Rc<dyn RenderingContext>)
        .map_err(|e| format!("{e:?}"))
}

fn servo_thread(
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    wake: Arc<WakeFlag>,
    certificate_path: Option<String>,
) {
    let size = PhysicalSize::new(1280, 720);
    let ctx: Rc<dyn RenderingContext> = match create_rendering_context(size) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("RenderingContext failed: {e}");
            while let Some(cmd) = rx.blocking_recv() {
                reject_cmd(cmd, "RenderingContext failed");
            }
            return;
        }
    };

    #[allow(clippy::field_reassign_with_default)]
    let opts = {
        let mut opts = Opts::default();
        opts.certificate_path = certificate_path;
        opts
    };

    // Always verify TLS certificates against the system-installed root CA store
    // (rustls-platform-verifier / rustls-native-certs) instead of bundled webpki-roots.
    #[allow(clippy::field_reassign_with_default)]
    let preferences = {
        let mut preferences = Preferences::default();
        preferences.network_use_webpki_roots = false;
        preferences
    };

    let servo = ServoBuilder::default()
        .opts(opts)
        .preferences(preferences)
        .event_loop_waker(Box::new(FlagWaker(wake.clone())))
        .build();

    let mut tabs: HashMap<String, TabState> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut active: Option<String> = None;

    let stop = Cell::new(false);
    loop {
        while let Ok(cmd) = rx.try_recv() {
            if dispatch_cmd(
                cmd,
                &mut CmdLoop {
                    servo: &servo,
                    ctx: ctx.clone(),
                    wake: &wake,
                    tabs: &mut tabs,
                    order: &mut order,
                    active: &mut active,
                    stop: &stop,
                },
            ) {
                // Servo globals init once, so this thread is not replaced.
                // Forget the context too: dropping it on the way out crashes
                // the leaked Servo. The forgotten Servo clone keeps the
                // engine from running its teardown.
                std::mem::forget(ctx);
                return;
            }
        }

        match rx.try_recv() {
            Ok(cmd) => {
                if dispatch_cmd(
                    cmd,
                    &mut CmdLoop {
                        servo: &servo,
                        ctx: ctx.clone(),
                        wake: &wake,
                        tabs: &mut tabs,
                        order: &mut order,
                        active: &mut active,
                        stop: &stop,
                    },
                ) {
                    std::mem::forget(ctx);
                    return;
                }
            }
            Err(mpsc::error::TryRecvError::Empty) => {
                let spun = catch_unwind(AssertUnwindSafe(|| servo.spin_event_loop()));
                if let Err(payload) = spun {
                    tracing::error!(
                        "Servo event loop panicked: {}",
                        panic_message(payload.as_ref())
                    );
                }
                wake.wait_and_take(Duration::from_millis(10));
            }
            Err(mpsc::error::TryRecvError::Disconnected) => break,
        }
    }
}

fn dispatch_cmd(cmd: Cmd, state: &mut CmdLoop<'_>) -> bool {
    // A panic used to kill this thread. SERVO_TX is a OnceLock, and Servo
    // globals init once per process, so the thread cannot be replaced.
    // Dropping the oneshot answers the caller; later commands still run.
    let stop = state.stop;
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        handle_cmd(cmd, state);
    }));
    if let Err(payload) = panicked {
        tracing::error!(
            "Servo command panicked: {}",
            panic_message(payload.as_ref())
        );
    }
    stop.get()
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "non-string panic payload".to_string()
}

fn reject_cmd(cmd: Cmd, msg: &str) {
    let err = KovaxError::Backend(msg.into());
    match cmd {
        Cmd::Navigate { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Snapshot { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Markdown { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Click { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Fill { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Back { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Forward { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Reload { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Scroll { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Hover { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::SelectOption { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::PressKey { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::CreateTab { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::CloseTab { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::ListTabs { resp } => {
            let _ = resp.send(Err(err));
        }
        Cmd::FocusTab { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Screenshot { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::GetCookies { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::SetCookies { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::ClearCookies { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::EvaluateJs { resp, .. } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Health { resp } => {
            let _ = resp.send(Err(err));
        }
        Cmd::Shutdown { resp } => {
            let _ = resp.send(Ok(()));
        }
    }
}

struct CmdLoop<'a> {
    servo: &'a Servo,
    ctx: Rc<dyn RenderingContext>,
    wake: &'a WakeFlag,
    tabs: &'a mut HashMap<String, TabState>,
    order: &'a mut Vec<String>,
    active: &'a mut Option<String>,
    stop: &'a Cell<bool>,
}

fn handle_cmd(cmd: Cmd, state: &mut CmdLoop<'_>) {
    let servo = state.servo;
    let wake = state.wake;
    let ctx = state.ctx.clone();
    let stop = state.stop;
    let tabs = &mut *state.tabs;
    let order = &mut *state.order;
    let active = &mut *state.active;
    match cmd {
        Cmd::Shutdown { resp } => {
            tabs.clear();
            order.clear();
            *active = None;
            let _ = resp.send(Ok(()));
            // Leak servo to avoid SpiderMonkey teardown crashes, then leave
            // the thread. A second Servo cannot be built in this process.
            std::mem::forget(servo.clone());
            stop.set(true);
        }
        Cmd::Health { resp } => {
            let _ = resp.send(Ok(()));
        }
        Cmd::CreateTab { url, resp } => {
            let id = Uuid::new_v4().to_string();
            let del = Rc::new(TabDelegate::new());
            let initial = url.unwrap_or_else(|| "about:blank".into());
            let parsed =
                Url::parse(&initial).unwrap_or_else(|_| Url::parse("about:blank").unwrap());
            let wv = WebViewBuilder::new(servo, ctx)
                .delegate(del.clone())
                .url(parsed)
                .build();
            del.load_status.set(LoadStatus::Started);
            *del.url.borrow_mut() = initial.clone();
            wait_load(servo, wake, &del);
            let title = del.title.borrow().clone();
            let info = TabInfo {
                id: id.clone(),
                url: del.url.borrow().clone(),
                title: title.clone(),
                active: true,
            };
            tabs.insert(
                id.clone(),
                TabState {
                    webview: wv,
                    delegate: del,
                    url: info.url.clone(),
                    title,
                    roles: HashMap::new(),
                },
            );
            order.push(id.clone());
            *active = Some(id);
            let _ = resp.send(Ok(info));
        }
        Cmd::CloseTab { tab_id, resp } => {
            if tabs.remove(&tab_id).is_none() {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            }
            order.retain(|id| id != &tab_id);
            if active.as_deref() == Some(tab_id.as_str()) {
                *active = order.last().cloned();
            }
            let _ = resp.send(Ok(()));
        }
        Cmd::ListTabs { resp } => {
            let list = order
                .iter()
                .filter_map(|id| tabs.get(id).map(|t| (id, t)))
                .map(|(id, t)| TabInfo {
                    id: id.clone(),
                    url: t.url.clone(),
                    title: t.title.clone(),
                    active: active.as_deref() == Some(id.as_str()),
                })
                .collect();
            let _ = resp.send(Ok(list));
        }
        Cmd::FocusTab { tab_id, resp } => {
            let Some(t) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            *active = Some(tab_id.clone());
            let _ = resp.send(Ok(TabInfo {
                id: tab_id,
                url: t.url.clone(),
                title: t.title.clone(),
                active: true,
            }));
        }
        Cmd::Navigate { tab_id, url, resp } => {
            let Some(tab) = tabs.get_mut(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            let parsed = match Url::parse(&url) {
                Ok(u) => u,
                Err(e) => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!("bad url: {e}"))));
                    return;
                }
            };
            tab.delegate.load_status.set(LoadStatus::Started);
            tab.webview.load(parsed);
            wait_load(servo, wake, &tab.delegate);
            tab.url = tab.delegate.url.borrow().clone();
            tab.title = tab.delegate.title.borrow().clone();
            let _ = resp.send(Ok(NavigateResult {
                url: tab.url.clone(),
                title: tab.title.clone(),
                status: 200,
            }));
        }
        Cmd::Snapshot { tab_id, resp } => {
            let Some(tab) = tabs.get_mut(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            let js = r#"
                (() => {
                    const elements = [];
                    const selectors = 'a, button, input, textarea, select, [role], [onclick], [tabindex]';
                    const els = document.querySelectorAll(selectors);
                    for (const el of els) {
                        const rect = el.getBoundingClientRect();
                        if (rect.width === 0 || rect.height === 0) continue;
                        const role = el.getAttribute('role') || el.tagName.toLowerCase();
                        const name = el.getAttribute('aria-label') ||
                                     el.getAttribute('placeholder') ||
                                     (el.textContent || '').trim().slice(0, 100) ||
                                     el.getAttribute('title') || '';
                        const value = el.value || el.getAttribute('value') || '';
                        elements.push({ role, name, value });
                    }
                    return JSON.stringify({
                        url: location.href,
                        title: document.title || '',
                        elements
                    });
                })()
            "#;
            match eval_js(servo, wake, &tab.webview, js) {
                Ok(JSValue::String(s)) => {
                    let parsed: serde_json::Value =
                        serde_json::from_str(&s).unwrap_or(serde_json::json!({}));
                    let url = parsed
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&tab.url)
                        .to_string();
                    let title = parsed
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&tab.title)
                        .to_string();
                    tab.url = url.clone();
                    tab.title = title.clone();
                    tab.roles.clear();
                    let mut children = Vec::new();
                    if let Some(arr) = parsed.get("elements").and_then(|v| v.as_array()) {
                        for (idx, el) in arr.iter().enumerate() {
                            let ref_id = format!("e{}", idx + 1);
                            let role = el
                                .get("role")
                                .and_then(|v| v.as_str())
                                .unwrap_or("generic")
                                .to_string();
                            let name = el
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let value = el
                                .get("value")
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string());
                            tab.roles.insert(ref_id.clone(), role.clone());
                            children.push(A11yNode {
                                ref_id,
                                role,
                                name,
                                value,
                                children: Vec::new(),
                            });
                        }
                    }
                    let _ = resp.send(Ok(Snapshot {
                        url,
                        title: title.clone(),
                        tree: A11yNode {
                            ref_id: "root".into(),
                            role: "RootWebArea".into(),
                            name: title,
                            value: None,
                            children,
                        },
                    }));
                }
                Ok(other) => {
                    let _ = resp.send(Err(KovaxError::Backend(format!(
                        "snapshot: unexpected JS value {other:?}"
                    ))));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::Markdown { tab_id, resp } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            let js = r#"
                (() => {
                    const title = document.title || '';
                    const url = location.href;
                    const body = document.body ? document.body.innerText : '';
                    return `# ${title}\n\nURL: ${url}\n\n${body}`;
                })()
            "#;
            match eval_js(servo, wake, &tab.webview, js) {
                Ok(JSValue::String(s)) => {
                    let _ = resp.send(Ok(s));
                }
                Ok(other) => {
                    let _ = resp.send(Ok(format!("{other:?}")));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::Click {
            tab_id,
            ref_id,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            if !tab.roles.contains_key(&ref_id) {
                let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                return;
            }
            let ref_num: usize = match ref_id.trim_start_matches('e').parse() {
                Ok(n) => n,
                Err(_) => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                        "invalid ref: {ref_id}"
                    ))));
                    return;
                }
            };
            let js = format!(
                r#"
                (() => {{
                    const selectors = 'a, button, input, textarea, select, [role], [onclick], [tabindex]';
                    const els = [...document.querySelectorAll(selectors)].filter(el => {{
                        const rect = el.getBoundingClientRect();
                        return rect.width > 0 && rect.height > 0;
                    }});
                    const el = els[{idx}];
                    if (!el) return 'missing';
                    el.click();
                    return 'ok';
                }})()
                "#,
                idx = ref_num - 1
            );
            match eval_js(servo, wake, &tab.webview, &js) {
                Ok(JSValue::String(s)) if s == "ok" => {
                    let _ = resp.send(Ok(()));
                }
                Ok(_) => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::Fill {
            tab_id,
            ref_id,
            text,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            let role = match tab.roles.get(&ref_id) {
                Some(r) => r.as_str(),
                None => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                    return;
                }
            };
            if role != "textbox" && role != "searchbox" && role != "input" {
                let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                    "ref `{ref_id}` role `{role}` is not fillable"
                ))));
                return;
            }
            let ref_num: usize = match ref_id.trim_start_matches('e').parse() {
                Ok(n) => n,
                Err(_) => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                        "invalid ref: {ref_id}"
                    ))));
                    return;
                }
            };
            let text_json = serde_json::to_string(&text).unwrap_or_else(|_| "\"\"".into());
            let js = format!(
                r#"
                (() => {{
                    const selectors = 'a, button, input, textarea, select, [role], [onclick], [tabindex]';
                    const els = [...document.querySelectorAll(selectors)].filter(el => {{
                        const rect = el.getBoundingClientRect();
                        return rect.width > 0 && rect.height > 0;
                    }});
                    const el = els[{idx}];
                    if (!el) return 'missing';
                    el.focus();
                    el.value = {text};
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return 'ok';
                }})()
                "#,
                idx = ref_num - 1,
                text = text_json
            );
            match eval_js(servo, wake, &tab.webview, &js) {
                Ok(JSValue::String(s)) if s == "ok" => {
                    let _ = resp.send(Ok(()));
                }
                Ok(_) => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::Back { tab_id, resp } => {
            let Some(tab) = tabs.get_mut(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            // history.length includes the current entry; <= 1 means nothing to go back to.
            match eval_js(servo, wake, &tab.webview, "history.length > 1") {
                Ok(JSValue::Boolean(false)) => {
                    let _ = resp.send(Err(KovaxError::Navigation(
                        "no history entry to go back to".into(),
                    )));
                    return;
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                    return;
                }
                _ => {}
            }
            tab.delegate.load_status.set(LoadStatus::Started);
            let _ = eval_js(servo, wake, &tab.webview, "history.back()");
            wait_load(servo, wake, &tab.delegate);
            tab.url = tab.delegate.url.borrow().clone();
            tab.title = tab.delegate.title.borrow().clone();
            let _ = resp.send(Ok(NavigateResult {
                url: tab.url.clone(),
                title: tab.title.clone(),
                status: 200,
            }));
        }
        Cmd::Forward { tab_id, resp } => {
            let Some(tab) = tabs.get_mut(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            tab.delegate.load_status.set(LoadStatus::Started);
            let _ = eval_js(servo, wake, &tab.webview, "history.forward()");
            wait_load(servo, wake, &tab.delegate);
            tab.url = tab.delegate.url.borrow().clone();
            tab.title = tab.delegate.title.borrow().clone();
            let _ = resp.send(Ok(NavigateResult {
                url: tab.url.clone(),
                title: tab.title.clone(),
                status: 200,
            }));
        }
        Cmd::Reload { tab_id, resp } => {
            let Some(tab) = tabs.get_mut(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            tab.delegate.load_status.set(LoadStatus::Started);
            let _ = eval_js(servo, wake, &tab.webview, "location.reload()");
            wait_load(servo, wake, &tab.delegate);
            tab.url = tab.delegate.url.borrow().clone();
            tab.title = tab.delegate.title.borrow().clone();
            let _ = resp.send(Ok(NavigateResult {
                url: tab.url.clone(),
                title: tab.title.clone(),
                status: 200,
            }));
        }
        Cmd::Scroll {
            tab_id,
            direction,
            amount,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            if !matches!(
                direction.as_str(),
                "up" | "down" | "left" | "right" | "top" | "bottom"
            ) {
                let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                    "invalid scroll direction: {direction} (use up|down|left|right|top|bottom)"
                ))));
                return;
            }
            let dir_json = serde_json::to_string(&direction).unwrap_or_else(|_| "\"down\"".into());
            let amount_json = amount
                .filter(|a| *a > 0)
                .map(|a| a.to_string())
                .unwrap_or_else(|| "0".to_string());
            let js = format!(
                r#"
                (() => {{
                    const dir = {dir};
                    const amount = {amount};
                    const vh = window.innerHeight || 800;
                    const vw = window.innerWidth || 600;
                    if (dir === 'top') {{ window.scrollTo(0, 0); return 'ok'; }}
                    if (dir === 'bottom') {{ window.scrollTo(0, document.documentElement.scrollHeight); return 'ok'; }}
                    let dx = 0, dy = 0;
                    if (dir === 'left') dx = -(amount > 0 ? amount : vw);
                    else if (dir === 'right') dx = amount > 0 ? amount : vw;
                    else if (dir === 'up') dy = -(amount > 0 ? amount : vh);
                    else dy = amount > 0 ? amount : vh;
                    window.scrollBy(dx, dy);
                    return 'ok';
                }})()
                "#,
                dir = dir_json,
                amount = amount_json
            );
            match eval_js(servo, wake, &tab.webview, &js) {
                Ok(JSValue::String(s)) if s == "ok" => {
                    let _ = resp.send(Ok(()));
                }
                Ok(_) => {
                    let _ = resp.send(Err(KovaxError::Backend(
                        "scroll: unexpected JS result".into(),
                    )));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::Hover {
            tab_id,
            ref_id,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            if !tab.roles.contains_key(&ref_id) {
                let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                return;
            }
            let ref_num: usize = match ref_id.trim_start_matches('e').parse() {
                Ok(n) => n,
                Err(_) => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                        "invalid ref: {ref_id}"
                    ))));
                    return;
                }
            };
            let js = format!(
                r#"
                (() => {{
                    const selectors = 'a, button, input, textarea, select, [role], [onclick], [tabindex]';
                    const els = [...document.querySelectorAll(selectors)].filter(el => {{
                        const rect = el.getBoundingClientRect();
                        return rect.width > 0 && rect.height > 0;
                    }});
                    const el = els[{idx}];
                    if (!el) return 'missing';
                    el.dispatchEvent(new MouseEvent('mouseover', {{ bubbles: true, cancelable: true }}));
                    el.dispatchEvent(new MouseEvent('mouseenter', {{ bubbles: false, cancelable: true }}));
                    el.dispatchEvent(new MouseEvent('mousemove', {{ bubbles: true, cancelable: true }}));
                    return 'ok';
                }})()
                "#,
                idx = ref_num - 1
            );
            match eval_js(servo, wake, &tab.webview, &js) {
                Ok(JSValue::String(s)) if s == "ok" => {
                    let _ = resp.send(Ok(()));
                }
                Ok(_) => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::SelectOption {
            tab_id,
            ref_id,
            value,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            let role = match tab.roles.get(&ref_id) {
                Some(r) => r.as_str(),
                None => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                    return;
                }
            };
            if role != "select" {
                let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                    "ref `{ref_id}` role `{role}` is not a select element"
                ))));
                return;
            }
            let ref_num: usize = match ref_id.trim_start_matches('e').parse() {
                Ok(n) => n,
                Err(_) => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                        "invalid ref: {ref_id}"
                    ))));
                    return;
                }
            };
            let value_json = serde_json::to_string(&value).unwrap_or_else(|_| "\"\"".into());
            let js = format!(
                r#"
                (() => {{
                    const selectors = 'a, button, input, textarea, select, [role], [onclick], [tabindex]';
                    const els = [...document.querySelectorAll(selectors)].filter(el => {{
                        const rect = el.getBoundingClientRect();
                        return rect.width > 0 && rect.height > 0;
                    }});
                    const el = els[{idx}];
                    if (!el) return 'missing';
                    if (el.tagName !== 'SELECT') return 'not-select';
                    const target = {value};
                    let found = false;
                    for (const opt of el.options) {{
                        if (opt.value === target || opt.text.trim() === target) {{
                            el.value = opt.value;
                            found = true;
                            break;
                        }}
                    }}
                    if (!found) return 'no-option';
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return 'ok';
                }})()
                "#,
                idx = ref_num - 1,
                value = value_json
            );
            match eval_js(servo, wake, &tab.webview, &js) {
                Ok(JSValue::String(s)) if s == "ok" => {
                    let _ = resp.send(Ok(()));
                }
                Ok(JSValue::String(s)) if s == "not-select" => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                        "ref `{ref_id}` is not a <select> element"
                    ))));
                }
                Ok(JSValue::String(s)) if s == "no-option" => {
                    let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                        "no option matching `{value}` in select {ref_id}"
                    ))));
                }
                Ok(_) => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(ref_id)));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::PressKey {
            tab_id,
            key,
            ref_id,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            if let Some(ref rid) = ref_id {
                if !tab.roles.contains_key(rid) {
                    let _ = resp.send(Err(KovaxError::RefNotFound(rid.clone())));
                    return;
                }
            }
            let key_json = serde_json::to_string(&key).unwrap_or_else(|_| "\"\"".into());
            // Keep a copy for error reporting; `ref_id` is moved below.
            let err_ref = ref_id.clone().unwrap_or_default();
            // Target element: ref when given, otherwise the focused element.
            let target_js = match ref_id {
                Some(rid) => {
                    let ref_num: usize = match rid.trim_start_matches('e').parse() {
                        Ok(n) => n,
                        Err(_) => {
                            let _ = resp.send(Err(KovaxError::InvalidArgument(format!(
                                "invalid ref: {rid}"
                            ))));
                            return;
                        }
                    };
                    format!(
                        r#"
                        const selectors = 'a, button, input, textarea, select, [role], [onclick], [tabindex]';
                        const els = [...document.querySelectorAll(selectors)].filter(el => {{
                            const rect = el.getBoundingClientRect();
                            return rect.width > 0 && rect.height > 0;
                        }});
                        const el = els[{idx}];
                        if (!el) return 'missing';
                        el.focus();
                        "#,
                        idx = ref_num - 1
                    )
                }
                None => "const el = document.activeElement || document.body;".to_string(),
            };
            let js = format!(
                r#"
                (() => {{
                    {target}
                    const key = {key};
                    const init = {{ key: key, bubbles: true, cancelable: true }};
                    el.dispatchEvent(new KeyboardEvent('keydown', init));
                    el.dispatchEvent(new KeyboardEvent('keyup', init));
                    return 'ok';
                }})()
                "#,
                target = target_js,
                key = key_json
            );
            match eval_js(servo, wake, &tab.webview, &js) {
                Ok(JSValue::String(s)) if s == "ok" => {
                    let _ = resp.send(Ok(()));
                }
                Ok(_) => {
                    let _ = resp.send(Err(KovaxError::RefNotFound(err_ref)));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::Screenshot { tab_id, resp } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            tab.webview.paint();
            let slot: ScreenshotSlot = Rc::new(RefCell::new(None));
            let slot_cb = slot.clone();
            tab.webview.take_screenshot(None, move |result| {
                *slot_cb.borrow_mut() = Some(match result {
                    Ok(img) => {
                        let mut buf = Vec::new();
                        let enc = image::codecs::png::PngEncoder::new(&mut buf);
                        use image::ImageEncoder;
                        match enc.write_image(
                            img.as_raw(),
                            img.width(),
                            img.height(),
                            image::ExtendedColorType::Rgba8,
                        ) {
                            Ok(()) => Ok(buf),
                            Err(e) => Err(format!("png encode: {e}")),
                        }
                    }
                    Err(e) => Err(format!("{e:?}")),
                });
            });
            let deadline = Instant::now() + LOOP_BUDGET;
            while Instant::now() < deadline && slot.borrow().is_none() {
                servo.spin_event_loop();
                wake.wait_and_take(Duration::from_millis(20));
            }
            let out = match slot.borrow_mut().take() {
                Some(Ok(bytes)) if !bytes.is_empty() => Ok(bytes),
                Some(Ok(_)) => Err(KovaxError::Backend("empty screenshot".into())),
                Some(Err(e)) => Err(KovaxError::Backend(e)),
                None => Err(KovaxError::Backend("screenshot timeout".into())),
            };
            let _ = resp.send(out);
        }
        Cmd::GetCookies { tab_id, resp } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            // No per-context cookie API — read document.cookie for the active page.
            match eval_js(servo, wake, &tab.webview, "document.cookie") {
                Ok(JSValue::String(s)) => {
                    let mut out = Vec::new();
                    let host = Url::parse(&tab.url)
                        .ok()
                        .and_then(|u| u.host_str().map(|h| h.to_string()))
                        .unwrap_or_default();
                    for part in s.split(';') {
                        let part = part.trim();
                        if part.is_empty() {
                            continue;
                        }
                        if let Some((n, v)) = part.split_once('=') {
                            out.push(PersistedCookie {
                                name: n.trim().into(),
                                value: v.trim().into(),
                                domain: host.clone(),
                                path: "/".into(),
                                secure: tab.url.starts_with("https"),
                                http_only: false,
                                expires: None,
                            });
                        }
                    }
                    let _ = resp.send(Ok(out));
                }
                Ok(_) => {
                    let _ = resp.send(Ok(Vec::new()));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
        Cmd::SetCookies {
            tab_id,
            cookies,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            for c in cookies {
                let js = format!(
                    "document.cookie = {}",
                    serde_json::to_string(&format!(
                        "{}={}; path={}",
                        c.name,
                        c.value,
                        if c.path.is_empty() { "/" } else { &c.path }
                    ))
                    .unwrap_or_else(|_| "''".into())
                );
                let _ = eval_js(servo, wake, &tab.webview, &js);
            }
            let _ = resp.send(Ok(()));
        }
        Cmd::ClearCookies { tab_id, resp } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            let js = r#"
                (() => {
                    const cookies = document.cookie.split(';');
                    for (const c of cookies) {
                        const name = c.split('=')[0].trim();
                        if (name) document.cookie = name + '=; Max-Age=0; path=/';
                    }
                    return 'ok';
                })()
            "#;
            let _ = eval_js(servo, wake, &tab.webview, js);
            let _ = resp.send(Ok(()));
        }
        Cmd::EvaluateJs {
            tab_id,
            script,
            resp,
        } => {
            let Some(tab) = tabs.get(&tab_id) else {
                let _ = resp.send(Err(KovaxError::TabNotFound(tab_id)));
                return;
            };
            match eval_js(servo, wake, &tab.webview, &script) {
                Ok(v) => {
                    let _ = resp.send(Ok(jsvalue_to_json(&v)));
                }
                Err(e) => {
                    let _ = resp.send(Err(e));
                }
            }
        }
    }
}

fn wait_load(servo: &Servo, wake: &WakeFlag, del: &TabDelegate) {
    let deadline = Instant::now() + LOOP_BUDGET;
    while Instant::now() < deadline {
        servo.spin_event_loop();
        if del.load_status.get() == LoadStatus::Complete {
            return;
        }
        wake.wait_and_take(Duration::from_millis(20));
    }
}

fn eval_js(servo: &Servo, wake: &WakeFlag, webview: &WebView, script: &str) -> Result<JSValue> {
    let deadline = Instant::now() + LOOP_BUDGET;
    let slot: JsEvalSlot = Rc::new(RefCell::new(None));
    let slot_cb = slot.clone();
    webview.evaluate_javascript(script, move |result| {
        *slot_cb.borrow_mut() = Some(result.map_err(|e| format!("{e:?}")));
    });
    while Instant::now() < deadline {
        servo.spin_event_loop();
        if slot.borrow().is_some() {
            break;
        }
        wake.wait_and_take(Duration::from_millis(20));
    }
    let out = match slot.borrow_mut().take() {
        Some(Ok(v)) => Ok(v),
        Some(Err(e)) => Err(KovaxError::Backend(format!("JS eval failed: {e}"))),
        None => Err(KovaxError::Backend("JS eval timeout".into())),
    };
    out
}

fn jsvalue_to_json(val: &JSValue) -> serde_json::Value {
    match val {
        JSValue::Undefined | JSValue::Null => serde_json::Value::Null,
        JSValue::Boolean(b) => serde_json::json!(b),
        JSValue::Number(n) => serde_json::json!(n),
        JSValue::String(s)
        | JSValue::Element(s)
        | JSValue::ShadowRoot(s)
        | JSValue::Frame(s)
        | JSValue::Window(s) => serde_json::Value::String(s.clone()),
        JSValue::Array(arr) => serde_json::Value::Array(arr.iter().map(jsvalue_to_json).collect()),
        JSValue::Object(map) => {
            let mut obj = serde_json::Map::new();
            for (k, v) in map {
                obj.insert(k.clone(), jsvalue_to_json(v));
            }
            serde_json::Value::Object(obj)
        }
    }
}

#[async_trait]
impl BrowserBackend for ServoBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Servo
    }

    async fn navigate(&self, tab_id: &str, url: &str) -> Result<NavigateResult> {
        // Pre-check is done by MCP layer; post-check final URL here too.
        let result = self
            .send(|resp| Cmd::Navigate {
                tab_id: tab_id.into(),
                url: url.into(),
                resp,
            })
            .await?;
        self.post_nav_check(tab_id, result).await
    }

    async fn snapshot(&self, tab_id: &str) -> Result<Snapshot> {
        self.send(|resp| Cmd::Snapshot {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn markdown(&self, tab_id: &str) -> Result<String> {
        self.send(|resp| Cmd::Markdown {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn click(&self, tab_id: &str, ref_id: &str) -> Result<()> {
        self.send(|resp| Cmd::Click {
            tab_id: tab_id.into(),
            ref_id: ref_id.into(),
            resp,
        })
        .await
    }

    async fn fill(&self, tab_id: &str, ref_id: &str, text: &str) -> Result<()> {
        self.send(|resp| Cmd::Fill {
            tab_id: tab_id.into(),
            ref_id: ref_id.into(),
            text: text.into(),
            resp,
        })
        .await
    }

    async fn back(&self, tab_id: &str) -> Result<NavigateResult> {
        let result = self
            .send(|resp| Cmd::Back {
                tab_id: tab_id.into(),
                resp,
            })
            .await?;
        self.post_nav_check(tab_id, result).await
    }

    async fn forward(&self, tab_id: &str) -> Result<NavigateResult> {
        let result = self
            .send(|resp| Cmd::Forward {
                tab_id: tab_id.into(),
                resp,
            })
            .await?;
        self.post_nav_check(tab_id, result).await
    }

    async fn reload(&self, tab_id: &str) -> Result<NavigateResult> {
        let result = self
            .send(|resp| Cmd::Reload {
                tab_id: tab_id.into(),
                resp,
            })
            .await?;
        self.post_nav_check(tab_id, result).await
    }

    async fn scroll(&self, tab_id: &str, direction: &str, amount: Option<i64>) -> Result<()> {
        self.send(|resp| Cmd::Scroll {
            tab_id: tab_id.into(),
            direction: direction.into(),
            amount,
            resp,
        })
        .await
    }

    async fn hover(&self, tab_id: &str, ref_id: &str) -> Result<()> {
        self.send(|resp| Cmd::Hover {
            tab_id: tab_id.into(),
            ref_id: ref_id.into(),
            resp,
        })
        .await
    }

    async fn select_option(&self, tab_id: &str, ref_id: &str, value: &str) -> Result<()> {
        self.send(|resp| Cmd::SelectOption {
            tab_id: tab_id.into(),
            ref_id: ref_id.into(),
            value: value.into(),
            resp,
        })
        .await
    }

    async fn press_key(&self, tab_id: &str, key: &str, ref_id: Option<&str>) -> Result<()> {
        self.send(|resp| Cmd::PressKey {
            tab_id: tab_id.into(),
            key: key.into(),
            ref_id: ref_id.map(|s| s.to_string()),
            resp,
        })
        .await
    }

    async fn create_tab(&self, url: Option<&str>) -> Result<TabInfo> {
        self.send(|resp| Cmd::CreateTab {
            url: url.map(|s| s.to_string()),
            resp,
        })
        .await
    }

    async fn close_tab(&self, tab_id: &str) -> Result<()> {
        self.send(|resp| Cmd::CloseTab {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn list_tabs(&self) -> Result<Vec<TabInfo>> {
        self.send(|resp| Cmd::ListTabs { resp }).await
    }

    async fn focus_tab(&self, tab_id: &str) -> Result<TabInfo> {
        self.send(|resp| Cmd::FocusTab {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn screenshot(&self, tab_id: &str) -> Result<Vec<u8>> {
        self.send(|resp| Cmd::Screenshot {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn shutdown(&self) -> Result<()> {
        self.send(|resp| Cmd::Shutdown { resp }).await
    }

    async fn health(&self) -> Result<()> {
        self.send(|resp| Cmd::Health { resp }).await
    }

    fn running(&self) -> bool {
        SERVO_TX
            .get()
            .and_then(|slot| slot.as_ref().ok())
            .is_some_and(|slot| !slot.thread.is_finished())
    }

    async fn get_cookies(&self, tab_id: &str) -> Result<Vec<PersistedCookie>> {
        self.send(|resp| Cmd::GetCookies {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn set_cookies(&self, tab_id: &str, cookies: &[PersistedCookie]) -> Result<()> {
        self.send(|resp| Cmd::SetCookies {
            tab_id: tab_id.into(),
            cookies: cookies.to_vec(),
            resp,
        })
        .await
    }

    async fn clear_cookies(&self, tab_id: &str) -> Result<()> {
        self.send(|resp| Cmd::ClearCookies {
            tab_id: tab_id.into(),
            resp,
        })
        .await
    }

    async fn evaluate_js(&self, tab_id: &str, script: &str) -> Result<serde_json::Value> {
        // Policy for arbitrary JS is enforced by the MCP layer / extractors.
        self.send(|resp| Cmd::EvaluateJs {
            tab_id: tab_id.into(),
            script: script.into(),
            resp,
        })
        .await
    }
}
