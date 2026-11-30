//! Screen layout: a header, the session list beside the detail pane, a footer.

mod activity;
mod detail;
mod list;
mod thread;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, Focus};

pub const ACCENT: Color = Color::Cyan;
pub const LABEL: Color = Color::DarkGray;
/// The row a cursor sits on, in both the session list and the Activity pane.
pub const SELECTED_BG: Color = Color::Indexed(238);

/// The focused half of the screen is the one with the coloured border.
pub fn border_color(focused: bool) -> Color {
    if focused {
        ACCENT
    } else {
        LABEL
    }
}

/// Context colour, shared by the list column and the detail gauge so one
/// session never reads as two different severities.
pub fn context_color(ratio: f64) -> Color {
    if ratio >= 0.85 {
        Color::Red
    } else if ratio >= 0.60 {
        Color::Yellow
    } else {
        Color::Green
    }
}

/// Status colour, shared by the list glyph and the detail heading. Waiting is
/// yellow so the one state that needs a human stands apart from the two that
/// do not.
pub fn status_color(status: crate::model::Status) -> Color {
    match status {
        crate::model::Status::Waiting => Color::Yellow,
        crate::model::Status::Busy => Color::Green,
        crate::model::Status::Idle => Color::Blue,
        crate::model::Status::Other => Color::DarkGray,
    }
}

/// A bar in eighth blocks, `cells` wide.
/// Any use shows at least one sliver.
pub fn bar(ratio: f64, cells: usize) -> String {
    const PARTS: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
    let eighths = ((ratio.clamp(0.0, 1.0) * (cells * 8) as f64).ceil() as usize).min(cells * 8);
    let mut out = String::with_capacity(cells * 3);
    for cell in 0..cells {
        let filled = eighths.saturating_sub(cell * 8).min(8);
        out.push(if filled == 0 { ' ' } else { PARTS[filled - 1] });
    }
    out
}

pub fn label_value<'a>(label: &'a str, value: impl Into<String>) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("{label:<12}"), Style::new().fg(LABEL)),
        Span::raw(value.into()),
    ])
}

pub fn draw(frame: &mut Frame, app: &App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_header(frame, app, header);

    // Browsing the trace docks its full text at the bottom.
    let preview = preview_rows(app, body);
    let [body, dock] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(preview)]).areas(body);
    if preview > 0 {
        activity::draw_preview(frame, app, dock);
    }

    let [list_area, pane_area] = split_body(app, body);
    list::draw(frame, app, list_area);
    detail::draw(frame, app, pane_area);

    draw_footer(frame, app, footer);

    if app.focus == Focus::Trace {
        activity::draw_trace(frame, app, frame.area());
    }
    if app.focus == Focus::Thread {
        thread::draw(frame, app, frame.area());
    }
    if app.show_help {
        draw_help(frame, frame.area());
    }
}

/// Below this width the list sits above the pane.
const STACK_BELOW: u16 = 90;

/// Side by side, or stacked on narrow screens.
fn split_body(app: &App, body: Rect) -> [Rect; 2] {
    if body.width >= STACK_BELOW {
        return Layout::horizontal([Constraint::Percentage(38), Constraint::Min(0)]).areas(body);
    }
    // The empty hint needs four rows.
    let rows_needed = if app.sessions.is_empty() { 4 } else { app.sessions.len() };
    let wanted = rows_needed as u16 + 2;
    let rows = wanted.min(body.height * 2 / 5).max(3.min(body.height));
    Layout::vertical([Constraint::Length(rows), Constraint::Min(0)]).areas(body)
}

/// Preview height: fits the text, at most a third.
fn preview_rows(app: &App, body: Rect) -> u16 {
    let browsing = matches!(app.focus, Focus::Pane | Focus::Filter);
    if !browsing || app.tab != crate::app::Tab::Activity {
        return 0;
    }
    let wanted = activity::preview_height(app, body.width);
    if wanted == 0 {
        return 0;
    }
    wanted.clamp(3, (body.height / 3).max(3))
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let busy = app
        .sessions
        .iter()
        .filter(|s| s.status == crate::model::Status::Busy)
        .count();
    let waiting = app
        .sessions
        .iter()
        .filter(|s| s.status == crate::model::Status::Waiting)
        .count();

    let mut spans = vec![
        Span::styled(
            " dancefloor ",
            Style::new().fg(Color::Black).bg(ACCENT).bold(),
        ),
        Span::raw(" "),
        Span::styled(
            format!(
                "{} session{}",
                app.sessions.len(),
                plural(app.sessions.len())
            ),
            Style::new().bold(),
        ),
        Span::styled(" · ", Style::new().fg(LABEL)),
        Span::styled(format!("{busy} busy"), Style::new().fg(Color::Green)),
        Span::styled(" · ", Style::new().fg(LABEL)),
        // Reversed rather than merely coloured: across a header of grey text,
        // a filled block is what the eye lands on first.
        Span::styled(
            format!(
                " {} {waiting} waiting ",
                crate::model::Status::Waiting.glyph()
            ),
            if waiting > 0 {
                Style::new().fg(Color::Black).bg(Color::Yellow).bold()
            } else {
                Style::new().fg(LABEL)
            },
        ),
        Span::styled(" · ", Style::new().fg(LABEL)),
        Span::styled(format!("sort {}", app.sort.label()), Style::new().fg(LABEL)),
        Span::styled(" · ", Style::new().fg(LABEL)),
        Span::styled(
            format!("every {}s", app.interval.as_secs().max(1)),
            Style::new().fg(LABEL),
        ),
    ];

    if let Some(spend) = fleet_spend(app) {
        spans.push(Span::styled(" · ", Style::new().fg(LABEL)));
        spans.push(Span::styled(
            format!("spend {}", crate::model::cost_short(spend)),
            Style::new().fg(LABEL),
        ));
    }

    // A failed scan must be visible without opening a pane; it means the whole
    // list is stale, not just one row.
    if let Some(error) = &app.scan_error {
        spans.push(Span::styled(
            format!("  scan failed: {error}"),
            Style::new().fg(Color::Red).bold(),
        ));
    }
    for warning in &app.provider_warnings {
        spans.push(Span::styled(
            format!("  {} unavailable: {}", warning.provider, warning.message),
            Style::new().fg(Color::Yellow),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// What the whole fleet has billed. None when nothing reported a cost, because
/// a $0.00 total would claim the fleet was free rather than unmeasured.
fn fleet_spend(app: &App) -> Option<f64> {
    app.sessions
        .iter()
        .filter_map(|session| session.detail.cost.as_ref())
        .map(|cost| cost.cost_usd)
        .reduce(|total, cost| total + cost)
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    // The keys change with the focus, so the footer says what the arrows do
    // right now rather than what they do most of the time.
    let keys: &[(&str, &str)] = match app.focus {
        Focus::Sessions => &[
            ("j/k", "move"),
            ("enter", "focus pane"),
            ("/", "filter"),
            ("o", "log"),
            ("O", "explorer"),
            ("S", "summary"),
            ("tab", "pane"),
            ("1-5", "jump"),
            ("s", "sort"),
            ("q", "quit"),
        ],
        Focus::Pane => &[
            ("↑/↓", "scroll"),
            ("enter", "open"),
            ("/", "filter"),
            ("esc", "sessions"),
            ("tab", "pane"),
            ("1-5", "jump"),
            ("q", "quit"),
        ],
        Focus::Trace => &[("↑/↓", "prev/next"), ("y", "copy"), ("esc", "close")],
        Focus::Filter => &[
            ("enter", "keep"),
            ("esc", "clear"),
            ("↑/↓", "move"),
            ("ctrl-u", "erase"),
        ],
        Focus::Thread => &[
            ("j/k", "scroll"),
            ("space/b", "page"),
            ("g/G", "ends"),
            ("o", "raw log"),
            ("O", "explorer"),
            ("esc", "close"),
        ],
    };
    // Add keys while they fit; keep room for help.
    let help: &[(&str, &str)] = match app.focus {
        Focus::Sessions | Focus::Pane => &[("?", "help")],
        _ => &[],
    };
    let width = |pair: &(&str, &str)| pair.0.chars().count() + pair.1.chars().count() + 2;
    let mut room = (area.width as usize).saturating_sub(help.iter().map(width).sum());
    let mut spans = Vec::new();
    let push = |spans: &mut Vec<Span>, (key, action): &(&str, &str)| {
        spans.push(Span::styled(format!(" {key} "), Style::new().fg(ACCENT)));
        spans.push(Span::styled(action.to_string(), Style::new().fg(LABEL)));
    };
    for pair in keys {
        if width(pair) > room {
            break;
        }
        room -= width(pair);
        push(&mut spans, pair);
    }
    for pair in help {
        push(&mut spans, pair);
    }
    if let Some(job) = &app.summary_job {
        spans.push(Span::styled(
            format!("   summarizing {}…", job.name),
            Style::new().fg(ACCENT),
        ));
    }
    if let Some(notice) = &app.notice {
        spans.push(Span::styled(
            format!("   {notice}"),
            Style::new().fg(Color::Yellow),
        ));
    }
    if app.sessions.is_empty() {
        spans.push(Span::styled(
            "   no live sessions",
            Style::new().fg(Color::Yellow),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let lines = vec![
        Line::from(Span::styled("dancefloor", Style::new().fg(ACCENT).bold())),
        Line::raw(""),
        label_value("j / ↓", "next session"),
        label_value("k / ↑", "previous session"),
        label_value("enter", "focus the pane, then open a call or agent"),
        label_value("esc", "back to the session list"),
        label_value("/", "filter Activity: type:bash or words"),
        label_value("tab / l", "next pane"),
        label_value("shift-tab", "previous pane"),
        label_value("1 - 5", "Detail / Agents / Prompt / Usage / Activity"),
        label_value("s", "cycle sort order"),
        label_value("r", "refresh now"),
        label_value("y", "copy an open trace"),
        label_value("↑ / ↓", "previous or next open trace"),
        label_value("g / G", "top or end of an agent thread"),
        label_value("o", "open the raw log in $EDITOR"),
        label_value("O", "open the trajectory explorer in a browser"),
        label_value("S", "write an AI summary, then open the explorer"),
        label_value("? ", "close this help"),
        label_value("q", "quit"),
        Line::raw(""),
        Line::from(vec![
            Span::styled(
                format!("{:<12}", crate::model::Status::Waiting.glyph()),
                Style::new().fg(Color::Yellow).bold(),
            ),
            Span::raw("waiting for your input"),
        ]),
        Line::from(vec![
            Span::styled(
                format!("{:<12}", crate::model::Status::Busy.glyph()),
                Style::new().fg(Color::Green),
            ),
            Span::raw("working"),
        ]),
        Line::from(vec![
            Span::styled(
                format!("{:<12}", crate::model::Status::Idle.glyph()),
                Style::new().fg(Color::Blue),
            ),
            Span::raw("idle"),
        ]),
        Line::raw(""),
        Line::from(Span::styled(
            "Context is read from the transcript's newest usage block.",
            Style::new().fg(LABEL),
        )),
        Line::from(Span::styled(
            "A ~ on the limit means it was inferred; set --context-limit to pin it.",
            Style::new().fg(LABEL),
        )),
    ];

    let width = 64.min(area.width.saturating_sub(4));
    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(" help ")
                    .border_style(Style::new().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false }),
        popup,
    );
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}
