//! Browser backend abstraction — agents use Servo through this trait.

mod servo;
#[cfg(all(target_os = "linux", target_env = "musl"))]
mod swgl_gl;

pub use servo::ServoBackend;

use crate::error::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    #[default]
    Servo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabInfo {
    pub id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A11yNode {
    pub ref_id: String,
    pub role: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub children: Vec<A11yNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub url: String,
    pub title: String,
    pub tree: A11yNode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NavigateResult {
    pub url: String,
    pub title: String,
    pub status: u16,
}

/// A serializable cookie for persistence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
    /// Expiration as Unix timestamp. None = session cookie.
    #[serde(default)]
    pub expires: Option<f64>,
}

#[async_trait]
pub trait BrowserBackend: Send + Sync {
    fn kind(&self) -> BackendKind;

    async fn navigate(&self, tab_id: &str, url: &str) -> Result<NavigateResult>;

    async fn snapshot(&self, tab_id: &str) -> Result<Snapshot>;

    async fn markdown(&self, tab_id: &str) -> Result<String>;

    async fn click(&self, tab_id: &str, ref_id: &str) -> Result<()>;

    async fn fill(&self, tab_id: &str, ref_id: &str, text: &str) -> Result<()>;

    /// Go one step back in the tab's session history.
    async fn back(&self, tab_id: &str) -> Result<NavigateResult>;

    /// Go one step forward in the tab's session history.
    async fn forward(&self, tab_id: &str) -> Result<NavigateResult>;

    /// Reload the current document.
    async fn reload(&self, tab_id: &str) -> Result<NavigateResult>;

    /// Scroll the page. `direction` is up | down | left | right | top | bottom.
    /// `amount` is pixels; None scrolls by one viewport (ignored for top/bottom).
    async fn scroll(&self, tab_id: &str, direction: &str, amount: Option<i64>) -> Result<()>;

    /// Dispatch hover mouse events on the element behind `ref_id`.
    async fn hover(&self, tab_id: &str, ref_id: &str) -> Result<()>;

    /// Choose an option in a `<select>` by value or visible text.
    async fn select_option(&self, tab_id: &str, ref_id: &str, value: &str) -> Result<()>;

    /// Dispatch keyboard events. `ref_id` None targets the focused element.
    async fn press_key(&self, tab_id: &str, key: &str, ref_id: Option<&str>) -> Result<()>;

    async fn create_tab(&self, url: Option<&str>) -> Result<TabInfo>;

    async fn close_tab(&self, tab_id: &str) -> Result<()>;

    async fn list_tabs(&self) -> Result<Vec<TabInfo>>;

    async fn focus_tab(&self, tab_id: &str) -> Result<TabInfo>;

    /// Capture a PNG screenshot of the tab. Returns raw bytes.
    async fn screenshot(&self, tab_id: &str) -> Result<Vec<u8>>;

    /// Shut down this backend and release all resources.
    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    /// Whether this backend can serve traffic (`GET /ready`).
    async fn health(&self) -> Result<()> {
        Ok(())
    }

    /// False once the backend thread has exited. A dead thread is not restarted:
    /// Servo process globals initialize once.
    fn running(&self) -> bool {
        true
    }

    async fn get_cookies(&self, tab_id: &str) -> Result<Vec<PersistedCookie>>;

    async fn set_cookies(&self, tab_id: &str, cookies: &[PersistedCookie]) -> Result<()>;

    async fn clear_cookies(&self, tab_id: &str) -> Result<()>;

    async fn evaluate_js(&self, tab_id: &str, script: &str) -> Result<serde_json::Value>;
}

pub fn format_a11y_tree(node: &A11yNode, depth: usize) -> String {
    let indent = "  ".repeat(depth);
    let mut line = format!(
        "{indent}- {role} {name:?} [ref={ref_id}]",
        role = node.role,
        name = node.name,
        ref_id = node.ref_id
    );
    if let Some(value) = &node.value {
        line.push_str(&format!(" value={value:?}"));
    }
    let mut out = line;
    for child in &node.children {
        out.push('\n');
        out.push_str(&format_a11y_tree(child, depth + 1));
    }
    out
}
