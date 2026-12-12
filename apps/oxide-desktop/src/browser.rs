//! Window state that the chrome displays and acts on.

use crate::tabs::{NEW_TAB_URL, Tab, TabId, Tabs, resolve_input};

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub theme: egui::ThemePreference,
    pub reduced_motion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: egui::ThemePreference::System,
            reduced_motion: false,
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
}

#[derive(Debug, Default)]
pub struct Browser {
    pub tabs: Tabs,
    pub settings: Settings,
    /// Message about the last thing that could not be done.
    pub notice: Option<String>,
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
        }
    }

    pub fn title(&self, tab: &Tab) -> String {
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
