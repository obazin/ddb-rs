//! Draws the explorer: a header naming the file, the sidebar of relations,
//! the main panel with its tabs, a footer with the keys and the status, and
//! the popups over them.
//!
//! Rendering takes the application mutably only to scroll: a grid moves its
//! window of rows and columns so the selected cell stays on screen.

mod grid;
mod popup;
mod schema;
mod sidebar;
mod views;

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph, Wrap};

use crate::application::{Application, Focus, Loadable, StatusKind, Tab};
use crate::catalog::RelationKind;
use crate::format;
use crate::runner::Slot;
use crate::theme;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn render(frame: &mut Frame, application: &mut Application) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let sidebar_width = (body.width / 4).clamp(26, 44);
    let [sidebar_area, main_area] =
        Layout::horizontal([Constraint::Length(sidebar_width), Constraint::Fill(1)]).areas(body);

    render_header(frame, header, application);
    sidebar::render(frame, sidebar_area, application);
    render_main(frame, main_area, application);
    render_footer(frame, footer, application);
    popup::render(frame, application);
}

pub(crate) fn spinner(application: &Application) -> &'static str {
    SPINNER[(application.tick_count / 2) % SPINNER.len()]
}

/// A rounded panel, its border lit when focused.
pub(crate) fn panel(focused: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::border(focused))
}

/// A short message in the middle of an area.
pub(crate) fn render_centered(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let height = lines.len() as u16;
    let top = area.y + area.height.saturating_sub(height) / 2;
    let target = Rect::new(area.x, top, area.width, height.min(area.height));
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        target,
    );
}

/// DuckDB's message, as it printed it (its caret under the faulty spot
/// included).
pub(crate) fn render_error(frame: &mut Frame, area: Rect, message: &str) {
    let mut lines = vec![
        Line::from(vec![
            Span::styled(" ✗ ", theme::badge(theme::ERROR)),
            Span::styled(
                " DuckDB refused this",
                theme::error().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::default(),
    ];
    lines.extend(
        message
            .lines()
            .map(|line| Line::styled(line.to_string(), theme::error())),
    );
    let inner = area.inner(ratatui::layout::Margin::new(2, 1));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// A waiting message with the spinner and how long it has waited.
pub(crate) fn render_waiting(
    frame: &mut Frame,
    area: Rect,
    application: &Application,
    what: &str,
    slot: Slot,
) {
    let elapsed = application
        .running_for(slot)
        .map(|elapsed| format!(" · {}", format::duration(elapsed)))
        .unwrap_or_default();
    render_centered(
        frame,
        area,
        vec![
            Line::from(vec![
                Span::styled(
                    format!("{} ", spinner(application)),
                    Style::new().fg(theme::ACCENT),
                ),
                Span::raw(what.to_string()),
                Span::styled(elapsed, theme::muted()),
            ]),
            Line::styled("esc cancels", theme::faint()),
        ],
    );
}

fn render_header(frame: &mut Frame, area: Rect, application: &Application) {
    let file_name = application
        .cli()
        .database()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = application
        .cli()
        .database()
        .parent()
        .map(Path::display)
        .map(|folder| folder.to_string())
        .unwrap_or_default();
    let tables = application
        .catalog
        .relations
        .iter()
        .filter(|relation| relation.kind == RelationKind::Table)
        .count();
    let views = application.catalog.relations.len() - tables;
    let separator = Span::styled("  ·  ", theme::faint());
    let mut left = vec![
        Span::styled(" ◆ ddb-rs ", theme::badge(theme::ACCENT)),
        Span::raw("  "),
        Span::styled(file_name, theme::bold()),
    ];
    if let Some(size) = application.file_size {
        left.push(separator.clone());
        left.push(Span::raw(format::file_size(size)));
    }
    left.push(separator.clone());
    left.push(Span::styled(
        format!(
            "{}, {} in {}",
            format::counted(tables, "table", "tables"),
            format::counted(views, "view", "views"),
            format::counted(application.catalog.schema_count(), "schema", "schemas"),
        ),
        theme::muted(),
    ));
    left.push(separator);
    left.push(Span::styled(
        format!("DuckDB {}", application.version),
        theme::muted(),
    ));

    let left = Line::from(left);
    // The folder takes what the left side and the badge leave, if anything.
    let room_for_folder = (area.width as usize).saturating_sub(left.width() + 18);
    let right = Line::from(vec![
        Span::styled(format::truncate(&folder, room_for_folder), theme::faint()),
        Span::raw("  "),
        Span::styled(" READ-ONLY ", theme::badge(theme::SUCCESS)),
        Span::raw(" "),
    ])
    .right_aligned();

    let style = Style::new().bg(theme::SURFACE);
    frame.render_widget(Paragraph::new(left).style(style), area);
    frame.render_widget(Paragraph::new(right), area);
}

fn render_footer(frame: &mut Frame, area: Rect, application: &Application) {
    let mut spans = vec![Span::raw(" ")];
    for (key, action) in key_hints(application) {
        spans.push(Span::styled(*key, theme::key()));
        spans.push(Span::styled(format!(" {action}   "), theme::muted()));
    }
    let style = Style::new().bg(theme::SURFACE);
    frame.render_widget(Paragraph::new(Line::from(spans)).style(style), area);

    if let Some(status) = status_line(application, area.width as usize) {
        frame.render_widget(Paragraph::new(status.right_aligned()), area);
    }
}

/// The keys the footer offers for what has the keys now: a popup, the
/// filter, or the focused panel and its tab.
fn key_hints(application: &Application) -> &'static [(&'static str, &'static str)] {
    if application.popup.is_some() {
        &[("↑↓", "scroll"), ("esc", "close")]
    } else if application.filtering {
        &[
            ("type", "filter"),
            ("↑↓", "move"),
            ("⏎", "keep"),
            ("esc", "clear"),
        ]
    } else {
        match (application.focus, application.tab) {
            (Focus::Sidebar, _) => &[
                ("↑↓", "move"),
                ("/", "filter"),
                ("⏎", "open"),
                ("1-4", "tabs"),
                ("⇥", "focus"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (Focus::Editor, _) => &[
                ("F5", "run"),
                ("esc", "results"),
                ("⇥", "focus"),
                ("^c", "quit"),
            ],
            (Focus::Main, Tab::Data) => &[
                ("hjkl", "move"),
                ("s", "sort"),
                ("⏎", "row"),
                ("r", "reload"),
                ("⇥", "focus"),
                ("?", "help"),
            ],
            (Focus::Main, Tab::Schema) => &[
                ("↑↓", "columns"),
                ("1-4", "tabs"),
                ("⇥", "focus"),
                ("?", "help"),
            ],
            (Focus::Main, Tab::Summary) => &[
                ("⏎", "run · row"),
                ("r", "rerun"),
                ("esc", "cancel"),
                ("?", "help"),
            ],
            (Focus::Main, Tab::Query) => &[
                ("e", "edit"),
                ("F5", "run"),
                ("⏎", "row"),
                ("hjkl", "move"),
                ("?", "help"),
            ],
        }
    }
}

/// The footer's right side: a spinner while a query runs, otherwise the last
/// status, cut to half of the footer's `width`.
fn status_line(application: &Application, width: usize) -> Option<Line<'static>> {
    if application.any_running() {
        Some(Line::from(vec![
            Span::styled(spinner(application), Style::new().fg(theme::ACCENT)),
            Span::styled(" working ", theme::muted()),
        ]))
    } else {
        application.status.as_ref().map(|status| {
            let style = match status.kind {
                StatusKind::Information => theme::muted(),
                StatusKind::Error => theme::error(),
            };
            let width = (width / 2).max(10);
            Line::styled(format!("{} ", format::truncate(&status.text, width)), style)
        })
    }
}

fn render_main(frame: &mut Frame, area: Rect, application: &mut Application) {
    let focused = matches!(application.focus, Focus::Main | Focus::Editor);
    let mut tabs = vec![Span::raw(" ")];
    for (position, tab) in Tab::ALL.iter().enumerate() {
        let label = format!(" {} {} ", position + 1, tab.title());
        if *tab == application.tab {
            tabs.push(Span::styled(
                label,
                theme::badge(if focused { theme::ACCENT } else { theme::MUTED }),
            ));
        } else {
            tabs.push(Span::styled(label, theme::muted()));
        }
        tabs.push(Span::raw(" "));
    }
    let mut block = panel(focused).title(Line::from(tabs));
    if let Some(relation) = application.current_relation() {
        let count = match &application.count {
            Loadable::Ready(count) => format!("{} rows", format::grouped_count(*count)),
            Loadable::Loading => "counting…".to_string(),
            _ => String::new(),
        };
        let kind_style = match relation.kind {
            RelationKind::Table => theme::muted(),
            RelationKind::View => Style::new().fg(theme::VIEW),
        };
        block = block.title(
            Line::from(vec![
                Span::styled(relation.name.display(), theme::title(focused)),
                Span::styled(format!("  {}  ", relation.kind.label()), kind_style),
                Span::styled(count, theme::muted()),
                Span::raw(" "),
            ])
            .right_aligned(),
        );
    }
    let inner = block.inner(area);
    let bottom = match application.tab {
        Tab::Data => views::render_data(frame, inner, application),
        Tab::Schema => {
            schema::render(frame, inner, application);
            None
        }
        Tab::Summary => views::render_summary(frame, inner, application),
        Tab::Query => {
            views::render_query(frame, inner, application);
            None
        }
    };
    if let Some(bottom) = bottom {
        block = block.title_bottom(bottom.right_aligned());
    }
    frame.render_widget(block, area);
}
