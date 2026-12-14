//! Tabs, per-tab history and address-bar input handling. No UI types here.

use oxide_engine::Url;

pub const NEW_TAB_URL: &str = "about:newtab";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(u64);

#[derive(Debug)]
struct Entry {
    url: String,
    /// The page whose link led here; `None` if the user asked for it.
    from: Option<String>,
}

/// A tab's session history.
#[derive(Debug)]
pub struct Tab {
    pub id: TabId,
    entries: Vec<Entry>,
    current: usize,
}

impl Tab {
    fn new(id: TabId) -> Self {
        Self {
            id,
            entries: vec![Entry {
                url: NEW_TAB_URL.to_owned(),
                from: None,
            }],
            current: 0,
        }
    }

    pub fn url(&self) -> &str {
        &self.entries[self.current].url
    }

    pub fn source(&self) -> Option<&str> {
        self.entries[self.current].from.as_deref()
    }

    /// Goes to a new address, discarding any forward history.
    pub fn navigate(&mut self, url: String) {
        self.push(Entry { url, from: None });
    }

    /// Goes to the target of a link on the page at `from`.
    pub fn follow(&mut self, url: String, from: String) {
        self.push(Entry {
            url,
            from: Some(from),
        });
    }

    fn push(&mut self, entry: Entry) {
        if entry.url == self.url() {
            return;
        }
        self.entries.truncate(self.current + 1);
        self.entries.push(entry);
        self.current += 1;
    }

    /// Records that the current entry resolved to a different address, as after
    /// a redirect, without adding history.
    pub fn replace_url(&mut self, url: String) {
        self.entries[self.current].url = url;
    }

    pub fn can_go_back(&self) -> bool {
        self.current > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.current + 1 < self.entries.len()
    }

    pub fn back(&mut self) -> bool {
        let can = self.can_go_back();
        self.current -= usize::from(can);
        can
    }

    pub fn forward(&mut self) -> bool {
        let can = self.can_go_forward();
        self.current += usize::from(can);
        can
    }
}

/// The open tabs of a window. There is always at least one.
#[derive(Debug)]
pub struct Tabs {
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            tabs: vec![Tab::new(TabId(0))],
            active: 0,
            next_id: 1,
        }
    }
}

impl Tabs {
    pub fn iter(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter()
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn active(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    #[cfg(test)]
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// Opens a new tab at the end and focuses it.
    pub fn open(&mut self) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        self.tabs.push(Tab::new(id));
        self.active = self.tabs.len() - 1;
        id
    }

    pub fn select(&mut self, id: TabId) {
        if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
            self.active = index;
        }
    }

    pub fn select_index(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    /// Moves focus by `step` tabs, wrapping around.
    pub fn cycle(&mut self, step: isize) {
        let len = self.tabs.len() as isize;
        self.active = (self.active as isize + step).rem_euclid(len) as usize;
    }

    /// Closes a tab. Closing the only tab leaves a fresh one behind.
    pub fn close(&mut self, id: TabId) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.open();
        } else if index < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
    }
}

/// Where words typed in the address bar are searched for. This version of the
/// DuckDuckGo results page works without scripts.
const SEARCH: &str = "https://html.duckduckgo.com/html/";

/// Turns what was typed into the address bar into a URL: the address itself, a
/// file path, or else a search for the words.
pub fn resolve_input(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Enter an address".to_owned());
    }
    if input.starts_with("about:") || input.starts_with("data:") || input.contains("://") {
        return Ok(input.to_owned());
    }
    // A Windows drive path such as `C:\pages\a.html`.
    if let [drive, b':', b'\\' | b'/', ..] = input.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        let path = input[2..].replace('\\', "/");
        return Ok(format!(
            "file:///{}:{}",
            char::from(*drive),
            encode_path(&path)
        ));
    }
    if input.starts_with('/') {
        return Ok(format!("file://{}", encode_path(input)));
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or_default();
    let name = host.split(':').next().unwrap_or_default();
    // An IPv6 address is written in brackets and has no dot.
    let numbered = host.starts_with('[') && host.contains(']');
    if !host.contains(char::is_whitespace)
        && (name == "localhost" || name.contains('.') || numbered)
    {
        let local = name == "localhost" || name == "127.0.0.1" || host.starts_with("[::1]");
        let scheme = if local { "http" } else { "https" };
        return Ok(format!("{scheme}://{input}"));
    }
    Url::parse_with_params(SEARCH, [("q", input)])
        .map(String::from)
        .map_err(|e| e.to_string())
}

/// Escapes the characters that would otherwise end or corrupt a URL path.
fn encode_path(path: &str) -> String {
    path.replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigating_after_back_drops_forward_history() {
        let mut tabs = Tabs::default();
        let tab = tabs.active_mut();
        tab.navigate("a:".into());
        tab.navigate("b:".into());
        assert!(tab.back());
        assert_eq!(tab.url(), "a:");
        assert!(tab.can_go_forward());
        tab.navigate("c:".into());
        assert!(!tab.can_go_forward());
        assert!(tab.back());
        assert!(tab.back());
        assert_eq!(tab.url(), NEW_TAB_URL);
        assert!(!tab.back());
    }

    #[test]
    fn closing_keeps_a_sensible_tab_focused() {
        let mut tabs = Tabs::default();
        let first = tabs.active().id;
        let second = tabs.open();
        let third = tabs.open();
        tabs.select(second);
        tabs.close(first);
        assert_eq!(tabs.active().id, second);
        tabs.close(second);
        assert_eq!(tabs.active().id, third);
        tabs.close(third);
        assert_eq!(tabs.len(), 1);
        assert_ne!(tabs.active().id, third);
    }

    #[test]
    fn cycling_wraps() {
        let mut tabs = Tabs::default();
        tabs.open();
        tabs.cycle(1);
        assert_eq!(tabs.active_index(), 0);
        tabs.cycle(-1);
        assert_eq!(tabs.active_index(), 1);
    }

    #[test]
    fn address_bar_input() {
        let ok = |s| resolve_input(s).unwrap();
        assert_eq!(ok(" example.com/a b "), "https://example.com/a b");
        assert_eq!(ok("http://example.com"), "http://example.com");
        assert_eq!(ok("localhost:8000/x"), "http://localhost:8000/x");
        assert_eq!(ok("127.0.0.1"), "http://127.0.0.1");
        assert_eq!(ok("/tmp/my page#1.html"), "file:///tmp/my%20page%231.html");
        assert_eq!(ok(r"C:\my pages\a.html"), "file:///C:/my%20pages/a.html");
        assert_eq!(ok("about:newtab"), "about:newtab");
        assert_eq!(ok("[::1]:8000/x"), "http://[::1]:8000/x");
        let search = "https://html.duckduckgo.com/html/?q=";
        assert_eq!(ok("rust browsers"), format!("{search}rust+browsers"));
        assert_eq!(ok("weather"), format!("{search}weather"));
        assert_eq!(
            ok("what is 2.5 + 1 & why?"),
            format!("{search}what+is+2.5+%2B+1+%26+why%3F")
        );
        assert!(resolve_input("  ").is_err());
    }
}
