//! Window state that the chrome displays and acts on.

use std::collections::HashMap;

use oxide_engine::{Request, Submission, Url};
use oxide_network::{Purpose, check};

use crate::tabs::{NEW_TAB_URL, Tab, TabId, Tabs, resolve_input};

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub theme: egui::ThemePreference,
    pub reduced_motion: bool,
    /// Page magnification; the interface is not affected.
    pub zoom: f32,
    /// Whether the scripts of pages loaded from now on are run.
    pub javascript: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: egui::ThemePreference::System,
            reduced_motion: false,
            zoom: 1.0,
            javascript: false,
        }
    }
}

/// Something the user asked for through the chrome.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Raw address-bar input.
    Navigate(String),
    Back,
    Forward,
    Reload,
    NewTab,
    CloseTab(TabId),
    SelectTab(TabId),
    SelectTabIndex(usize),
    CycleTab(isize),
    /// A link on the active page was activated.
    FollowLink {
        url: Url,
        new_tab: bool,
    },
    /// A form on the active page was sent.
    Submit(Submission),
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

const ZOOM_STEPS: [f32; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];

#[derive(Debug, Default)]
pub struct Browser {
    pub tabs: Tabs,
    pub settings: Settings,
    /// Titles of the loaded pages.
    pub titles: HashMap<TabId, String>,
    /// Message about the last thing that could not be done.
    pub notice: Option<String>,
    /// A form sent from the active tab, waiting to be loaded.
    pub submitted: Option<Request>,
}

impl Browser {
    pub fn apply(&mut self, action: Action) {
        self.notice = None;
        match action {
            Action::Navigate(input) => match resolve_input(&input) {
                Ok(url) => {
                    tracing::info!(%url, "navigate");
                    self.tabs.active_mut().navigate(url);
                }
                Err(message) => self.notice = Some(message),
            },
            Action::Back => {
                self.tabs.active_mut().back();
            }
            Action::Forward => {
                self.tabs.active_mut().forward();
            }
            Action::Reload => tracing::info!(url = self.tabs.active().url(), "reload"),
            Action::NewTab => {
                self.tabs.open();
            }
            Action::CloseTab(id) => self.tabs.close(id),
            Action::SelectTab(id) => self.tabs.select(id),
            Action::SelectTabIndex(index) => self.tabs.select_index(index),
            Action::CycleTab(step) => self.tabs.cycle(step),
            Action::FollowLink { url, new_tab } => self.follow(url, new_tab),
            Action::Submit(submission) => self.submit(submission),
            Action::ZoomIn => {
                let zoom = self.settings.zoom;
                let next = ZOOM_STEPS.into_iter().find(|&z| z > zoom + 0.001);
                self.settings.zoom = next.unwrap_or(zoom);
            }
            Action::ZoomOut => {
                let zoom = self.settings.zoom;
                let next = ZOOM_STEPS.into_iter().rev().find(|&z| z < zoom - 0.001);
                self.settings.zoom = next.unwrap_or(zoom);
            }
            Action::ZoomReset => self.settings.zoom = 1.0,
        }
    }

    fn follow(&mut self, url: Url, new_tab: bool) {
        let from = self.tabs.active().url().to_owned();
        if let Ok(source) = Url::parse(&from)
            && let Err(error) = check(&url, Purpose::LinkNavigation { from: &source })
        {
            self.notice = Some(error.to_string());
            return;
        }
        if new_tab {
            self.tabs.open();
        }
        tracing::info!(%url, "follow link");
        self.tabs.active_mut().follow(url.into(), from);
    }

    fn submit(&mut self, submission: Submission) {
        let Submission { url, body, new_tab } = submission;
        let from = self.tabs.active().url().to_owned();
        let source = Url::parse(&from).ok();
        if let Some(source) = &source
            && let Err(error) = check(&url, Purpose::FormSubmission { from: source })
        {
            self.notice = Some(error.to_string());
            return;
        }
        if new_tab {
            self.tabs.open();
        }
        tracing::info!(%url, "send form");
        self.tabs.active_mut().follow(url.to_string(), from);
        self.submitted = Some(Request {
            url: url.into(),
            from: source,
            form: Some(body),
            scripts: false,
        });
    }

    pub fn title(&self, tab: &Tab) -> String {
        if let Some(title) = self.titles.get(&tab.id) {
            return title.clone();
        }
        let url = tab.url();
        if url == NEW_TAB_URL {
            return "New tab".to_owned();
        }
        let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
        let trimmed = rest.trim_end_matches('/');
        let name = if url.starts_with("file:") {
            trimmed.rsplit('/').next()
        } else {
            trimmed.split('/').next()
        };
        name.filter(|n| !n.is_empty()).unwrap_or(url).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_pages_cannot_link_to_local_files() {
        let mut browser = Browser::default();
        browser.apply(Action::Navigate("example.com".into()));
        browser.apply(Action::FollowLink {
            url: Url::parse("file:///etc/passwd").unwrap(),
            new_tab: true,
        });
        assert!(browser.notice.is_some());
        assert_eq!(browser.tabs.len(), 1);
        assert_eq!(browser.tabs.active().url(), "https://example.com");
    }

    #[test]
    fn followed_links_remember_their_source() {
        let mut browser = Browser::default();
        browser.apply(Action::Navigate("example.com".into()));
        browser.apply(Action::FollowLink {
            url: Url::parse("https://example.org/a").unwrap(),
            new_tab: false,
        });
        assert_eq!(browser.tabs.active().source(), Some("https://example.com"));
        browser.apply(Action::Back);
        assert_eq!(browser.tabs.active().source(), None);
    }

    #[test]
    fn zoom_stays_in_range() {
        let mut browser = Browser::default();
        for _ in 0..30 {
            browser.apply(Action::ZoomIn);
        }
        assert_eq!(browser.settings.zoom, 3.0);
        for _ in 0..30 {
            browser.apply(Action::ZoomOut);
        }
        assert_eq!(browser.settings.zoom, 0.5);
        browser.apply(Action::ZoomReset);
        assert_eq!(browser.settings.zoom, 1.0);
    }
}
