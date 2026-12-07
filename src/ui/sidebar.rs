//! The sidebar: the relations grouped under their schema, each with DuckDB's
//! estimate of its rows, and the filter above them.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use super::{panel, render_centered};
use crate::application::{Application, Focus};
use crate::catalog::{Relation, RelationKind};
use crate::format;
use crate::theme;

pub fn render(frame: &mut Frame, area: Rect, application: &Application) {
    let focused = application.focus == Focus::Sidebar;
    let title = Line::from(vec![
        Span::styled(" Relations ", theme::title(focused)),
        Span::styled(
            format!(
                "{}/{} ",
                application.visible.len(),
                application.catalog.relations.len()
            ),
            theme::faint(),
        ),
    ]);
    let block = panel(focused).title(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let show_filter = application.filtering || !application.filter.is_empty();
    let [filter_area, list_area] = Layout::vertical([
        Constraint::Length(if show_filter { 2 } else { 0 }),
        Constraint::Fill(1),
    ])
    .areas(inner);

    if show_filter {
        let cursor = if application.filtering { "▏" } else { "" };
        let filter = Line::from(vec![
            Span::styled(" / ", theme::key()),
            Span::raw(application.filter.clone()),
            Span::styled(cursor, Style::new().fg(theme::ACCENT)),
        ]);
        frame.render_widget(Paragraph::new(filter), filter_area);
    }

    if application.visible.is_empty() {
        let message = if application.catalog.relations.is_empty() {
            "no tables or views"
        } else {
            "nothing matches"
        };
        render_centered(
            frame,
            list_area,
            vec![Line::styled(message, theme::muted())],
        );
        return;
    }

    let (items, selected_line) = relation_items(application, list_area.width as usize, focused);
    let mut state = ListState::default().with_selected(Some(selected_line));
    let highlight = Style::new().bg(theme::SELECTION);
    frame.render_stateful_widget(
        List::new(items).highlight_style(highlight),
        list_area,
        &mut state,
    );
}

/// The visible relations as list items, under a heading for each schema, and
/// the line the sidebar's cursor is on.
fn relation_items(
    application: &Application,
    width: usize,
    focused: bool,
) -> (Vec<ListItem<'static>>, usize) {
    let needle = application.filter.to_lowercase();
    let mut items = Vec::new();
    let mut selected_line = 0;
    let mut previous_schema: Option<&str> = None;
    for (position, index) in application.visible.iter().enumerate() {
        let relation = &application.catalog.relations[*index];
        if previous_schema != Some(relation.name.schema.as_str()) {
            if previous_schema.is_some() {
                items.push(ListItem::new(Line::default()));
            }
            items.push(ListItem::new(schema_heading(&relation.name.schema)));
            previous_schema = Some(relation.name.schema.as_str());
        }
        let selected = position == application.sidebar_selected;
        if selected {
            selected_line = items.len();
        }
        let showing = application.current == Some(*index);
        items.push(ListItem::new(relation_line(
            relation,
            width,
            &needle,
            selected && focused,
            showing,
        )));
    }
    (items, selected_line)
}

/// `▾ schema`, over the schema's relations.
fn schema_heading(schema: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(" ▾ ", theme::faint()),
        Span::styled(
            schema.to_string(),
            theme::muted().add_modifier(Modifier::BOLD),
        ),
    ])
}

/// `▌ ▦ name ········ 1.2k`: the bar marks the cursor, the icon the kind,
/// and the name is bold when its rows are on screen.
fn relation_line(
    relation: &Relation,
    width: usize,
    needle: &str,
    cursor: bool,
    showing: bool,
) -> Line<'static> {
    let (icon, icon_style) = match relation.kind {
        RelationKind::Table => ("▦", theme::muted()),
        RelationKind::View => ("◫", Style::new().fg(theme::VIEW)),
    };
    let count = relation
        .estimated_rows
        .map(format::compact_count)
        .unwrap_or_default();
    let prefix_width = 5;
    let name_room = width.saturating_sub(prefix_width + format::width(&count) + 2);
    let name = format::truncate(&relation.name.name, name_room);
    let padding =
        width.saturating_sub(prefix_width + format::width(&name) + format::width(&count) + 1);

    let name_style = if showing { theme::bold() } else { Style::new() };
    let mut spans = vec![
        Span::styled(
            if cursor { " ▌" } else { "  " },
            Style::new().fg(theme::ACCENT),
        ),
        Span::raw(" "),
        Span::styled(icon, icon_style),
        Span::raw(" "),
    ];
    spans.extend(highlight_match(&name, needle, name_style));
    spans.push(Span::raw(" ".repeat(padding)));
    spans.push(Span::styled(count, theme::faint()));
    Line::from(spans)
}

/// `name` with the part matching the filter lit.
fn highlight_match(name: &str, needle: &str, style: Style) -> Vec<Span<'static>> {
    let lowered = name.to_lowercase();
    let found = (!needle.is_empty())
        .then(|| lowered.find(needle))
        .flatten()
        // Lowercasing can change byte lengths; only light ASCII-safe matches.
        .filter(|start| {
            lowered.len() == name.len()
                && name.is_char_boundary(*start)
                && name.is_char_boundary(start + needle.len())
        });
    match found {
        Some(start) => {
            let end = start + needle.len();
            vec![
                Span::styled(name[..start].to_string(), style),
                Span::styled(
                    name[start..end].to_string(),
                    style.fg(theme::ACCENT).add_modifier(Modifier::UNDERLINED),
                ),
                Span::styled(name[end..].to_string(), style),
            ]
        }
        None => vec![Span::styled(name.to_string(), style)],
    }
}
