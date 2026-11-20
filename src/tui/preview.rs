use ansi_to_tui::IntoText as _;
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
};

use crate::render::format_json_value;

#[derive(Debug, Default, Clone, Copy, Eq, PartialEq)]
pub(super) enum PreviewMode {
    #[default]
    Cell,
    Row,
}

#[derive(Debug, Clone)]
pub(super) struct PreviewContent {
    pub(super) text: Text<'static>,
    pub(super) line_count: usize,
}

#[derive(Debug, Clone)]
pub(super) struct PreviewCache {
    pub(super) row: usize,
    pub(super) column: usize,
    pub(super) width: u16,
    pub(super) editing: bool,
    pub(super) mode: PreviewMode,
    pub(super) content: PreviewContent,
}

pub(super) struct RowPreviewField<'a> {
    pub(super) name: &'a str,
    pub(super) value: &'a str,
    pub(super) type_name: &'a str,
    pub(super) dirty: bool,
}

pub(super) fn preview_content_for_row<'a>(
    fields: impl Iterator<Item = RowPreviewField<'a>> + Clone,
    content_width: u16,
) -> PreviewContent {
    let width = usize::from(content_width).max(1);
    let name_width = fields
        .clone()
        .map(|field| Line::raw(field.name).width() + if field.dirty { 2 } else { 0 })
        .max()
        .unwrap_or(1)
        .min(width.saturating_sub(3) / 2)
        .max(1);
    let label_style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
    let lines = fields
        .flat_map(|field| {
            let name = if field.dirty {
                format!("* {}", field.name)
            } else {
                field.name.to_owned()
            };
            let value = preview_text(field.value, field.type_name);
            if width < 7 {
                return wrap_text(Text::styled(name, label_style), width)
                    .into_iter()
                    .chain(wrap_text(value, width))
                    .collect::<Vec<_>>();
            }

            let names = wrap_text(Text::styled(name, label_style), name_width);
            let values = wrap_text(value, width - name_width - 3);
            let height = names.len().max(values.len());
            let mut names = names.into_iter();
            let mut values = values.into_iter();
            (0..height)
                .map(|_| {
                    let mut line = names.next().unwrap_or_default();
                    let padding = name_width.saturating_sub(line.width());
                    line.push_span(Span::raw(" ".repeat(padding)));
                    line.push_span(Span::styled(" │ ", Style::new().fg(Color::DarkGray)));
                    line.spans.extend(values.next().unwrap_or_default().spans);
                    line
                })
                .collect()
        })
        .collect::<Vec<_>>();

    PreviewContent {
        line_count: lines.len(),
        text: Text::from(lines),
    }
}

fn wrap_text(text: Text<'_>, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for source in &text.lines {
        let mut line = Line::default();
        let mut line_width = 0;
        for grapheme in source.styled_graphemes(text.style) {
            let grapheme_width = Span::raw(grapheme.symbol).width();
            if line_width > 0 && line_width + grapheme_width > width {
                lines.push(std::mem::take(&mut line));
                line_width = 0;
            }
            if let Some(span) = line.spans.last_mut()
                && span.style == grapheme.style
            {
                span.content.to_mut().push_str(grapheme.symbol);
            } else {
                line.push_span(Span::styled(grapheme.symbol.to_owned(), grapheme.style));
            }
            line_width += grapheme_width;
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(Line::default());
    }
    lines
}

pub(super) fn preview_content_for_value(
    value: &str,
    type_name: &str,
    content_width: u16,
) -> PreviewContent {
    let text = preview_text(value, type_name);
    let line_count = wrapped_line_count(&text, content_width.max(1));

    PreviewContent { text, line_count }
}

fn wrapped_line_count(text: &Text<'_>, width: u16) -> usize {
    let width = usize::from(width).max(1);
    text.lines
        .iter()
        .map(|line| line.width().max(1).div_ceil(width))
        .sum()
}

pub(super) fn preview_text(value: &str, type_name: &str) -> Text<'static> {
    if is_json_type(type_name)
        && let Ok(json) = serde_json::from_str(value)
        && let Ok(text) = format_json_value(json).into_text()
    {
        return text;
    }

    Text::from(value.to_owned())
}

pub(super) fn preview_plain_text(value: &str, type_name: &str) -> String {
    if is_json_type(type_name)
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(value)
    {
        return serde_json::to_string_pretty(&json).unwrap_or_else(|_| value.to_owned());
    }

    value.to_owned()
}

fn is_json_type(type_name: &str) -> bool {
    matches!(type_name.to_ascii_lowercase().as_str(), "json" | "jsonb")
}
