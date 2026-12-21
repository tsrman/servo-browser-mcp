use crate::audit::AuditLog;
use crate::browser::{format_a11y_tree, BrowserBackend};
use crate::content_block::ContentBlocker;
use crate::cookie_store::CookieStore;
use crate::error::KovaxError;
use crate::extractor::{ExtractResult, ExtractorRegistry};
use crate::policy::{PolicyConfig, PolicyGuard};
use crate::ratelimit::RateLimiter;
use crate::session::BrowserRuntime;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::*,
    schemars, tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler,
};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Instant;

const RATE_KEY: &str = "agent";

fn tool_err(err: KovaxError) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(err.to_mcp_message())])
}

fn base64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn text_ok(text: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text.into())])
}

fn json_ok<T: serde::Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let pretty = serde_json::to_string_pretty(value)
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
    Ok(text_ok(pretty))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GotoParams {
    #[schemars(
        description = "Absolute URL to open (https, or http for local/private addresses by default)"
    )]
    pub url: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SnapshotParams {
    #[serde(default)]
    #[schemars(description = "a11y | markdown | both (default a11y)")]
    pub format: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClickParams {
    #[schemars(description = "Element ref from the last snapshot, for example e3.")]
    pub ref_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FillParams {
    #[schemars(
        description = "Element ref from the last snapshot, for example e3. The element must be a textbox or searchbox."
    )]
    pub ref_id: String,
    #[schemars(description = "Text that replaces the current value of the field.")]
    pub text: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FocusTabParams {
    #[schemars(description = "Tab id returned by tabs.")]
    pub tab_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ExtractParams {
    #[schemars(description = "Extractor name (e.g. 'links', 'forms', 'meta', or custom name)")]
    pub extractor: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ScrollParams {
    #[schemars(description = "Scroll direction: up, down, left, right, top, or bottom.")]
    pub direction: String,
    #[serde(default)]
    #[schemars(
        description = "Pixels to scroll. Omit to scroll by one viewport. Ignored for top/bottom."
    )]
    pub amount: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct HoverParams {
    #[schemars(description = "Element ref from the last snapshot, for example e3.")]
    pub ref_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NewTabParams {
    #[serde(default)]
    #[schemars(
        description = "Optional URL to open in the new tab (policy-checked). Omit for about:blank."
    )]
    pub url: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CloseTabParams {
    #[schemars(description = "Tab id returned by tabs.")]
    pub tab_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SelectOptionParams {
    #[schemars(description = "Ref of a select element from the last snapshot.")]
    pub ref_id: String,
    #[schemars(description = "Option value or visible text to select.")]
    pub value: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PressKeyParams {
    #[schemars(
        description = "Key to press, e.g. Enter, Tab, Escape, ArrowDown, ArrowUp, or a single character."
    )]
    pub key: String,
    #[serde(default)]
    #[schemars(description = "Optional element ref to target. Defaults to the focused element.")]
    pub ref_id: Option<String>,
}

#[derive(Clone)]
pub struct KovaxServer {
    runtime: Arc<BrowserRuntime>,
    audit: Arc<AuditLog>,
    rate_limiter: Arc<RateLimiter>,
    content_blocker: Arc<ContentBlocker>,
    extractors: Arc<ExtractorRegistry>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

/// Dependencies for constructing a single-agent [`KovaxServer`].
pub struct KovaxServerDeps {
    pub policy: PolicyConfig,
    pub backend: Arc<dyn BrowserBackend>,
    pub cookie_store: CookieStore,
    pub cookie_profile: Option<String>,
    pub audit: AuditLog,
    pub rate_limiter: RateLimiter,
    pub content_blocker: ContentBlocker,
    pub extractor_defs: Vec<crate::extractor::ExtractorDef>,
}

impl KovaxServer {
    /// Tool metadata without starting Servo (for annotation / schema tests).
    pub fn tool_router_for_tests() -> ToolRouter<Self> {
        Self::tool_router()
    }

    /// Fully configured single-agent Servo server.
    pub async fn with_backend(deps: KovaxServerDeps) -> Result<Self, KovaxError> {
        let policy = Arc::new(PolicyGuard::new(deps.policy));
        let runtime = BrowserRuntime::new(
            policy,
            deps.backend,
            Arc::new(deps.cookie_store),
            deps.cookie_profile,
        )
        .await?;
        Ok(Self {
            runtime: Arc::new(runtime),
            audit: Arc::new(deps.audit),
            rate_limiter: Arc::new(deps.rate_limiter),
            content_blocker: Arc::new(deps.content_blocker),
            extractors: Arc::new(ExtractorRegistry::with_custom(&deps.extractor_defs)),
            tool_router: Self::tool_router(),
        })
    }

    pub async fn health(&self) -> crate::error::Result<()> {
        self.runtime.health().await
    }
}

#[tool_router]
impl KovaxServer {
    #[tool(
        description = "Navigate the active tab to a URL (policy-checked)",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn goto(
        &self,
        Parameters(params): Parameters<GotoParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "navigate") {
            self.audit
                .log_denied(RATE_KEY, "navigate", &params.url, &err.to_string());
            return Ok(tool_err(err));
        }

        let url = match self
            .runtime
            .policy()
            .check_navigation_resolved(&params.url)
            .await
        {
            Ok(url) => url,
            Err(err) => {
                self.audit
                    .log_denied(RATE_KEY, "navigate", &params.url, &err.to_string());
                return Ok(tool_err(err));
            }
        };

        if self.content_blocker.should_block(url.as_str()) {
            let msg = format!("content blocked: {}", url);
            self.audit
                .log_denied(RATE_KEY, "navigate", &params.url, &msg);
            return Ok(tool_err(KovaxError::PolicyDenied(msg)));
        }

        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };

        let start = Instant::now();
        match backend.navigate(&tab_id, url.as_str()).await {
            Ok(result) => {
                if let Err(_err) = self
                    .runtime
                    .policy()
                    .check_navigation_resolved(&result.url)
                    .await
                {
                    let msg = format!("redirect to blocked host: {}", result.url);
                    self.audit
                        .log_denied(RATE_KEY, "navigate", &params.url, &msg);
                    let _ = backend.navigate(&tab_id, "about:blank").await;
                    return Ok(tool_err(KovaxError::PolicyDenied(msg)));
                }

                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "navigate", &params.url, duration);
                json_ok(&serde_json::json!({
                    "tab_id": tab_id,
                    "url": result.url,
                    "title": result.title,
                    "status": result.status,
                }))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "navigate",
                    &params.url,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Return an accessibility snapshot with stable element refs for click/fill",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn snapshot(
        &self,
        Parameters(params): Parameters<SnapshotParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "snapshot") {
            return Ok(tool_err(err));
        }

        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };

        let start = Instant::now();
        let snap = match backend.snapshot(&tab_id).await {
            Ok(s) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_ok(RATE_KEY, "snapshot", &tab_id, duration);
                s
            }
            Err(err) => return Ok(tool_err(err)),
        };
        let format = params.format.unwrap_or_else(|| "a11y".into());

        let body = match format.as_str() {
            "markdown" => match backend.markdown(&tab_id).await {
                Ok(md) => md,
                Err(err) => return Ok(tool_err(err)),
            },
            "both" => {
                let md = match backend.markdown(&tab_id).await {
                    Ok(md) => md,
                    Err(err) => return Ok(tool_err(err)),
                };
                format!(
                    "URL: {}\nTitle: {}\n\n## Markdown\n\n{}\n\n## Accessibility tree\n\n{}",
                    snap.url,
                    snap.title,
                    md,
                    format_a11y_tree(&snap.tree, 0)
                )
            }
            _ => format!(
                "URL: {}\nTitle: {}\n\n{}",
                snap.url,
                snap.title,
                format_a11y_tree(&snap.tree, 0)
            ),
        };

        Ok(text_ok(body))
    }

    #[tool(
        description = "Read the active tab as markdown and change nothing. Use it for page text. Use snapshot instead when the next step is click or fill, because markdown has no element refs.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn markdown(&self) -> Result<CallToolResult, McpError> {
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        match backend.markdown(&tab_id).await {
            Ok(md) => Ok(text_ok(md)),
            Err(err) => Ok(tool_err(err)),
        }
    }

    #[tool(
        description = "Click an element by ref from snapshot",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn click(
        &self,
        Parameters(params): Parameters<ClickParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "click") {
            return Ok(tool_err(err));
        }

        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };

        let start = Instant::now();
        match backend.click(&tab_id, &params.ref_id).await {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "click", &params.ref_id, duration);
                Ok(text_ok(format!("clicked {}", params.ref_id)))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "click",
                    &params.ref_id,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Replace the text in a textbox or searchbox from the last snapshot. Call snapshot first. A ref that is not a text field returns an error.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn fill(
        &self,
        Parameters(params): Parameters<FillParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "fill") {
            return Ok(tool_err(err));
        }

        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };

        let start = Instant::now();
        match backend.fill(&tab_id, &params.ref_id, &params.text).await {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "fill", &params.ref_id, duration);
                Ok(text_ok(format!("filled {}", params.ref_id)))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_error(RATE_KEY, "fill", &params.ref_id, &err.to_string(), duration);
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Go one step back in the active tab's history. Returns the landed url and title.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn back(&self) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "navigate") {
            return Ok(tool_err(err));
        }
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend.back(&tab_id).await {
            Ok(result) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_ok(RATE_KEY, "back", &tab_id, duration);
                json_ok(&result)
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_error(RATE_KEY, "back", &tab_id, &err.to_string(), duration);
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Go one step forward in the active tab's history. Returns the landed url and title.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn forward(&self) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "navigate") {
            return Ok(tool_err(err));
        }
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend.forward(&tab_id).await {
            Ok(result) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_ok(RATE_KEY, "forward", &tab_id, duration);
                json_ok(&result)
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_error(RATE_KEY, "forward", &tab_id, &err.to_string(), duration);
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Reload the active tab's current page. Returns the reloaded url and title.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn reload(&self) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "navigate") {
            return Ok(tool_err(err));
        }
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend.reload(&tab_id).await {
            Ok(result) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_ok(RATE_KEY, "reload", &tab_id, duration);
                json_ok(&result)
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_error(RATE_KEY, "reload", &tab_id, &err.to_string(), duration);
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Scroll the active page. direction: up, down, left, right, top, or bottom. amount is pixels (omit for one viewport).",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn scroll(
        &self,
        Parameters(params): Parameters<ScrollParams>,
    ) -> Result<CallToolResult, McpError> {
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend
            .scroll(&tab_id, &params.direction, params.amount)
            .await
        {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "scroll", &params.direction, duration);
                Ok(text_ok(format!("scrolled {}", params.direction)))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "scroll",
                    &params.direction,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Hover over an element by ref from the last snapshot. Dispatches mouseover/mouseenter/mousemove events. Use to reveal menus or tooltips.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn hover(
        &self,
        Parameters(params): Parameters<HoverParams>,
    ) -> Result<CallToolResult, McpError> {
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend.hover(&tab_id, &params.ref_id).await {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "hover", &params.ref_id, duration);
                Ok(text_ok(format!("hovered {}", params.ref_id)))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "hover",
                    &params.ref_id,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Select an option in a select element by ref. value matches the option's value attribute or visible text. Fires input and change events.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn select_option(
        &self,
        Parameters(params): Parameters<SelectOptionParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "fill") {
            return Ok(tool_err(err));
        }
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend
            .select_option(&tab_id, &params.ref_id, &params.value)
            .await
        {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "select_option", &params.ref_id, duration);
                Ok(text_ok(format!(
                    "selected {} in {}",
                    params.value, params.ref_id
                )))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "select_option",
                    &params.ref_id,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Press a key (Enter, Tab, Escape, ArrowDown, etc.) on the focused element or a given ref. Synthetic events: JS handlers fire, but native form submission does not. Use fill then press_key Enter to submit.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn press_key(
        &self,
        Parameters(params): Parameters<PressKeyParams>,
    ) -> Result<CallToolResult, McpError> {
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        let start = Instant::now();
        match backend
            .press_key(&tab_id, &params.key, params.ref_id.as_deref())
            .await
        {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "press_key", &params.key, duration);
                Ok(text_ok(format!("pressed {}", params.key)))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "press_key",
                    &params.key,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Open a new tab, optionally at a policy-checked URL. The new tab becomes active.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn new_tab(
        &self,
        Parameters(params): Parameters<NewTabParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Err(err) = self.rate_limiter.check(RATE_KEY, "navigate") {
            return Ok(tool_err(err));
        }

        let url = match params.url {
            Some(ref u) => match self.runtime.policy().check_navigation_resolved(u).await {
                Ok(url) => Some(url),
                Err(err) => {
                    self.audit
                        .log_denied(RATE_KEY, "new_tab", u, &err.to_string());
                    return Ok(tool_err(err));
                }
            },
            None => None,
        };

        if let Some(ref u) = url {
            if self.content_blocker.should_block(u.as_str()) {
                let msg = format!("content blocked: {}", u);
                self.audit.log_denied(RATE_KEY, "new_tab", u.as_str(), &msg);
                return Ok(tool_err(KovaxError::PolicyDenied(msg)));
            }
        }

        let backend = self.runtime.backend();
        let existing = match backend.list_tabs().await {
            Ok(t) => t,
            Err(err) => return Ok(tool_err(err)),
        };
        let max_tabs = self.runtime.policy().config().max_tabs_per_session;
        if existing.len() >= max_tabs {
            let msg = format!("tab limit reached: {max_tabs}");
            self.audit.log_denied(RATE_KEY, "new_tab", "", &msg);
            return Ok(tool_err(KovaxError::PolicyDenied(msg)));
        }

        let start = Instant::now();
        match self.runtime.new_tab(url.as_ref().map(|u| u.as_str())).await {
            Ok(info) => {
                // Post-check the landed URL (redirects are not pre-gated).
                if self
                    .runtime
                    .policy()
                    .check_navigation_resolved(&info.url)
                    .await
                    .is_err()
                {
                    let _ = self.runtime.close_tab(&info.id).await;
                    let msg = format!("redirect to blocked host: {}", info.url);
                    self.audit.log_denied(RATE_KEY, "new_tab", &info.url, &msg);
                    return Ok(tool_err(KovaxError::PolicyDenied(msg)));
                }
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_ok(RATE_KEY, "new_tab", &info.url, duration);
                json_ok(&info)
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_error(RATE_KEY, "new_tab", "", &err.to_string(), duration);
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "Close a tab by id from tabs. Closes the active tab if needed; the next remaining tab becomes active.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn close_tab(
        &self,
        Parameters(params): Parameters<CloseTabParams>,
    ) -> Result<CallToolResult, McpError> {
        let start = Instant::now();
        match self.runtime.close_tab(&params.tab_id).await {
            Ok(()) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit
                    .log_ok(RATE_KEY, "close_tab", &params.tab_id, duration);
                Ok(text_ok(format!("closed tab {}", params.tab_id)))
            }
            Err(err) => {
                let duration = start.elapsed().as_millis() as u64;
                self.audit.log_error(
                    RATE_KEY,
                    "close_tab",
                    &params.tab_id,
                    &err.to_string(),
                    duration,
                );
                Ok(tool_err(err))
            }
        }
    }

    #[tool(
        description = "List open tabs",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn tabs(&self) -> Result<CallToolResult, McpError> {
        let backend = self.runtime.backend();
        match backend.list_tabs().await {
            Ok(tabs) => json_ok(&serde_json::json!({ "tabs": tabs })),
            Err(err) => Ok(tool_err(err)),
        }
    }

    #[tool(
        description = "Make one existing tab the active tab for later snapshot, markdown, click, and fill. Take tab_id from tabs.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn tab_focus(
        &self,
        Parameters(params): Parameters<FocusTabParams>,
    ) -> Result<CallToolResult, McpError> {
        match self.runtime.set_active_tab(&params.tab_id).await {
            Ok(info) => json_ok(&info),
            Err(err) => Ok(tool_err(err)),
        }
    }

    #[tool(
        description = "Return a PNG of the active tab and change nothing. Use it to check layout. For text or a ref to click, use markdown or snapshot.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn screenshot(&self) -> Result<CallToolResult, McpError> {
        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };
        match backend.screenshot(&tab_id).await {
            Ok(png_bytes) => {
                let b64 = base64_encode(&png_bytes);
                Ok(CallToolResult::success(vec![ContentBlock::Image(
                    ImageContent::new(b64, "image/png"),
                )]))
            }
            Err(err) => Ok(tool_err(err)),
        }
    }

    #[tool(
        description = "List all available extractors (built-in and custom)",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn extract_list(&self) -> Result<CallToolResult, McpError> {
        let list = self.extractors.list();
        json_ok(&list)
    }

    #[tool(
        description = "Run a custom extractor on the current page. Built-in extractors: links, forms, tables, meta, headings, images, scripts.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn extract(
        &self,
        Parameters(params): Parameters<ExtractParams>,
    ) -> Result<CallToolResult, McpError> {
        let extractor = match self.extractors.get(&params.extractor) {
            Some(e) => e,
            None => {
                return Ok(tool_err(KovaxError::InvalidArgument(format!(
                    "unknown extractor: {}. Use extract_list to see available extractors.",
                    params.extractor
                ))));
            }
        };

        let (backend, tab_id) = match self.runtime.require_active_tab().await {
            Ok(v) => v,
            Err(err) => return Ok(tool_err(err)),
        };

        let snap = match backend.snapshot(&tab_id).await {
            Ok(s) => s,
            Err(err) => return Ok(tool_err(err)),
        };

        if !self.extractors.url_matches(&params.extractor, &snap.url) {
            return Ok(tool_err(KovaxError::InvalidArgument(format!(
                "extractor '{}' does not match URL: {}",
                params.extractor, snap.url
            ))));
        }

        if !self.extractors.is_builtin(&params.extractor) {
            if let Err(err) = self.runtime.policy().check_evaluate_js() {
                self.audit
                    .log_denied(RATE_KEY, "extract", &params.extractor, &err.to_string());
                return Ok(tool_err(err));
            }
        }

        let data = match backend.evaluate_js(&tab_id, extractor.script()).await {
            Ok(val) => val,
            Err(err) => return Ok(tool_err(err)),
        };

        let result = ExtractResult {
            extractor: params.extractor.clone(),
            url: snap.url.clone(),
            data,
        };

        json_ok(&result)
    }

    #[tool(
        description = "Show backend kind, whether its thread is alive, and policy defaults",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn status(&self) -> Result<CallToolResult, McpError> {
        let cfg = self.runtime.policy().config();
        let backend_kind = format!("{:?}", self.runtime.backend().kind()).to_lowercase();
        let ready = self.runtime.backend_running();
        let mut body = serde_json::json!({
            "name": "servo-mcp",
            "version": env!("CARGO_PKG_VERSION"),
            "backend": backend_kind,
            "ready": ready,
            "model": "single-agent",
            "tls": {
                "system_roots": true,
            },
            "policy": {
                "block_private_networks": cfg.block_private_networks,
                "allow_http": cfg.allow_http,
                "allow_local_http": cfg.allow_local_http,
                "allow_file": cfg.allow_file,
                "allow_evaluate_js": cfg.allow_evaluate_js,
                "max_tabs_per_session": cfg.max_tabs_per_session,
                "allow_hosts": cfg.allow_hosts,
            }
        });
        if !ready {
            body["error"] = serde_json::json!("Servo thread stopped");
        }
        json_ok(&body)
    }
}

#[tool_handler]
impl ServerHandler for KovaxServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("servo-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Kovax is an agent-native browser runtime (Servo, single-agent). \
                 Prefer snapshot → click/fill by ref. \
                 One process shares one cookie jar. \
                 HTTP is allowed for local/private addresses and 127.0.0.0/8 by default; \
                 public HTTP, link-local/metadata, and JS eval are blocked by default. \
                 Redirects are checked after load (not Fetch.enable).",
            )
    }
}
