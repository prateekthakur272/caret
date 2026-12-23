//! The Developer and Report an Issue pages of Settings.

use std::process::Command;

use gpui::{
    ClipboardItem, Context, IntoElement, ParentElement, Styled, div, px,
};

use crate::ui::components::{Button, ListRow, Panel, RADIUS};
use crate::ui::settings::SettingsTab;
use crate::ui::workspace::CaretWorkspace;

const DEVELOPER: &str = "Prateek Thakur";
const DEVELOPER_HANDLE: &str = "@prateekthakur272";
const DEVELOPER_URL: &str = "https://github.com/prateekthakur272";
const MORE_APPS_URL: &str = "https://prateekthakur272.github.io/github-marketplace/";
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `macOS 15.1 (aarch64)`, or without the version if it cannot be read.
fn system_summary() -> String {
    let version = Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    let name = if version.is_empty() {
        "macOS".to_string()
    } else {
        format!("macOS {version}")
    };
    format!("{name} ({})", std::env::consts::ARCH)
}

/// A new-issue link with a template. Only the app version and the system are
/// filled in: no paths, commands or settings.
fn issue_url(system: &str) -> String {
    let body = format!(
        "**What happened?**\n\n\n**What did you expect?**\n\n\n\
         **Steps to reproduce**\n1. \n2. \n3. \n\n---\n\
         **Environment**\n- Caret {VERSION}\n- OS: {system}\n"
    );
    format!("{REPOSITORY}/issues/new?body={}", percent_encode(&body))
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

impl CaretWorkspace {
    pub(crate) fn render_developer_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let badge = |text: String| {
            div()
                .px(px(7.0))
                .py(px(1.0))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(t.border)
                .text_size(px(10.0))
                .text_color(t.text_muted)
                .child(text)
        };
        let link = |id: &'static str, label: &'static str, url: String| {
            let target = url.clone();
            ListRow::new(id, label, t)
                .glyph("↗", t.accent)
                .detail(url.trim_start_matches("https://").to_string())
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&target)))
        };

        let identity = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(48.0))
                    .rounded_full()
                    .border_1()
                    .border_color(t.accent)
                    .text_size(px(16.0))
                    .text_color(t.accent)
                    .child("PT"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(div().text_size(px(15.0)).text_color(t.text).child(DEVELOPER))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(t.text_dim)
                            .child("Developer of Caret"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(badge(format!("v{VERSION}")))
                            .child(badge("Rust + GPUI".to_string()))
                            .child(badge("MIT".to_string())),
                    ),
            )
            .child(
                Button::new("cfg-dev-profile", DEVELOPER_HANDLE, t)
                    .on_click(cx.listener(|_, _, _, cx| cx.open_url(DEVELOPER_URL))),
            );

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header("Developer", "Who makes Caret, and where to find it".into()))
            .child(Panel::new("DEVELOPER", t).child(identity))
            .child(
                Panel::new("LINKS", t)
                    .child(link("cfg-dev-source", "Source code", REPOSITORY.to_string()))
                    .child(link(
                        "cfg-dev-releases",
                        "Releases",
                        format!("{REPOSITORY}/releases"),
                    ))
                    .child(link("cfg-dev-apps", "More apps", MORE_APPS_URL.to_string())),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(t.text_dim)
                    .child("Bug reports, ideas and pull requests are welcome."),
            )
    }

    pub(crate) fn render_report_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let system = system_summary();
        let url = issue_url(&system);
        let open = url.clone();

        let actions = div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .child(
                Button::new("cfg-issue-open", "Open GitHub issue", t)
                    .primary()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&open))),
            )
            .child(Button::new("cfg-issue-copy", "Copy link", t).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                    this.settings.message = Some(("Issue link copied.".into(), false));
                    cx.notify();
                },
            )))
            .child(
                Button::new("cfg-issue-list", "Browse issues", t)
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.open_url(&format!("{REPOSITORY}/issues"))
                    })),
            );

        let line = |text: String| div().text_size(px(12.0)).text_color(t.text).child(text);

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "Report an Issue",
                "Opens a new issue in your browser · nothing is sent until you submit it".into(),
            ))
            .child(
                Panel::new("FILLED IN FOR YOU", t)
                    .child(line(format!("Caret {VERSION}")))
                    .child(line(system))
                    .child(div().text_size(px(11.0)).text_color(t.text_dim).child(
                        "No paths, commands, history or settings are included.",
                    )),
            )
            .child(actions)
    }
}

impl SettingsTab {
    /// Whether the page has text inputs that keys should be typed into.
    pub(crate) fn has_fields(self) -> bool {
        matches!(self, Self::Paths | Self::Scripts | Self::Ssh)
    }
}

#[cfg(test)]
mod tests {
    use super::{issue_url, percent_encode};

    #[test]
    fn encodes_everything_that_would_break_a_query() {
        assert_eq!(percent_encode("a b&c=#\n"), "a%20b%26c%3D%23%0A");
        assert_eq!(percent_encode("é"), "%C3%A9");
    }

    #[test]
    fn issue_link_carries_version_and_system() {
        let url = issue_url("macOS 15.1 (aarch64)");
        assert!(url.starts_with("https://github.com/prateekthakur272/caret/issues/new?body="));
        assert!(url.contains(env!("CARGO_PKG_VERSION")));
        assert!(url.contains("macOS%2015.1%20%28aarch64%29"));
    }
}
