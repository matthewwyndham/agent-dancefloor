//! The right-hand pane: five views over the selected session.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Tabs, Wrap};
use ratatui::Frame;

use crate::app::{App, Focus, Tab};
use crate::model::{
    cost_short, duration_ms_short, duration_short, tokens_short, CostState, Session, Status,
};
use crate::ui::activity::{clip, highlight};
use crate::ui::{bar, context_color, label_value, status_color, ACCENT, LABEL};

pub fn draw(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .border_style(Style::new().fg(crate::ui::border_color(app.focus != Focus::Sessions)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [tabs_area, content] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);

    frame.render_widget(tab_bar(app, tabs_area.width), tabs_area);

    let Some(session) = app.selected_session() else {
        frame.render_widget(
            Paragraph::new(Span::styled("Nothing selected.", Style::new().fg(LABEL))),
            content,
        );
        return;
    };

    match app.tab {
        Tab::Detail => draw_detail(frame, app, session, content),
        Tab::Agents => draw_agents(frame, app, session, content),
        Tab::Prompt => draw_prompt(frame, session, content),
        Tab::Usage => draw_usage(frame, app, session, content),
        Tab::Activity => super::activity::draw(frame, app, session, content),
    }
}

/// The tab bar, shortened until it fits.
fn tab_bar(app: &App, width: u16) -> Tabs<'static> {
    // Numbers and wide dividers, then less.
    let styles: [(bool, bool, &str); 4] = [
        (true, true, " │ "),
        (false, true, " │ "),
        (false, true, "│"),
        (true, false, "│"),
    ];
    let mut chosen = styles[styles.len() - 1];
    for style in styles {
        let (numbered, named, divider) = style;
        let used: usize = Tab::ALL
            .iter()
            .enumerate()
            .map(|(i, tab)| tab_title(i, *tab, numbered, named).width() + 2)
            .sum::<usize>()
            + divider.chars().count() * (Tab::ALL.len() - 1);
        if used <= width as usize {
            chosen = style;
            break;
        }
    }
    let (numbered, named, divider) = chosen;
    let titles: Vec<Line> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(i, tab)| tab_title(i, *tab, numbered, named))
        .collect();
    Tabs::new(titles)
        .select(app.tab.index())
        .highlight_style(Style::new().fg(ACCENT).bold())
        .divider(Span::styled(divider, Style::new().fg(LABEL)))
}

fn tab_title(index: usize, tab: Tab, numbered: bool, named: bool) -> Line<'static> {
    let mut spans = Vec::new();
    if numbered {
        let gap = if named { " " } else { "" };
        spans.push(Span::styled(format!("{}{gap}", index + 1), Style::new().fg(LABEL)));
    }
    if named {
        spans.push(Span::raw(tab.title()));
    }
    Line::from(spans)
}

fn draw_detail(frame: &mut Frame, app: &App, session: &Session, area: Rect) {
    let mut lines = heading_lines(session);
    lines.insert(1, context_line(app, session, area.width));
    lines.extend(location_lines(session));
    lines.extend(runtime_lines(session));
    lines.extend(problem_lines(&session.detail));

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

/// Name, status, and how long the status has held.
fn heading_lines(session: &Session) -> Vec<Line<'static>> {
    vec![
        Line::from(vec![
            Span::styled(
                format!("{}  ", session.client.label()),
                Style::new().fg(ACCENT).bold(),
            ),
            Span::styled(session.display_name(), Style::new().fg(ACCENT).bold()),
            Span::styled(
                format!(
                    "  {} {}",
                    session.status.glyph(),
                    session.status.description()
                ),
                // The waiting state is the reason to open this pane at all, so it
                // is coloured rather than left in label grey.
                if session.status == Status::Waiting {
                    Style::new().fg(status_color(session.status)).bold()
                } else {
                    Style::new().fg(LABEL)
                },
            ),
            Span::styled(
                session
                    .status_age_secs(App::now_ms())
                    .map(|s| format!(" for {}", duration_short(s)))
                    .unwrap_or_default(),
                Style::new().fg(LABEL),
            ),
        ]),
        Line::raw(""),
    ]
}

/// Where the session works and what it is working on.
fn location_lines(session: &Session) -> Vec<Line<'static>> {
    let detail = &session.detail;
    let mut lines = Vec::new();

    // The heading shows the title; keep the client's name.
    if !session.name.is_empty() && session.name != session.display_name() {
        lines.push(label_value("name", session.name.clone()));
    }
    lines.push(label_value(
        "cwd",
        session.cwd.to_string_lossy().to_string(),
    ));
    lines.push(label_value(
        "branch",
        detail.git_branch.clone().unwrap_or_else(|| "—".into()),
    ));

    if let Some(worktree) = &detail.worktree {
        lines.push(label_value(
            "worktree",
            format!("{} (from {})", worktree.name, worktree.original_branch),
        ));
        lines.push(label_value("wt branch", worktree.branch.clone()));
        lines.push(label_value("wt path", worktree.path.clone()));
    }
    if let Some(pr) = &detail.pull_request {
        lines.push(label_value(
            "pr",
            format!("#{} {}", pr.number, pr.repository),
        ));
        lines.push(label_value("pr url", pr.url.clone()));
    }

    lines.push(label_value(
        "model",
        detail.model.clone().unwrap_or_else(|| "—".into()),
    ));
    lines.push(label_value(
        "mode",
        format!(
            "{} · perms {}",
            detail.mode.clone().unwrap_or_else(|| "—".into()),
            detail.permission_mode.clone().unwrap_or_else(|| "—".into()),
        ),
    ));
    if let Some(effort) = &detail.effort {
        lines.push(label_value("effort", effort.clone()));
    }
    lines
}

/// How long it has run, and what it costs to run.
fn runtime_lines(session: &Session) -> Vec<Line<'static>> {
    let detail = &session.detail;
    let mut lines = vec![
        Line::raw(""),
        label_value("uptime", duration_short(session.uptime_secs(App::now_ms()))),
        label_value(
            "last write",
            detail
                .transcript_age_secs
                .map(|s| format!("{} ago", duration_short(s)))
                .unwrap_or_else(|| "—".into()),
        ),
    ];

    if let Some(proc) = &session.proc {
        lines.push(label_value(
            "process",
            format!(
                "pid {} · cpu {:.1}% · rss {} MiB",
                session.pid,
                proc.cpu_percent,
                proc.rss_kib / 1024
            ),
        ));
    }
    lines.push(label_value(
        "client",
        format!(
            "v{} · {} · {}",
            session.version, session.kind, session.entrypoint
        ),
    ));
    lines.push(label_value(
        "agents",
        format!("{} spawned", detail.subagents.len()),
    ));
    lines
}

/// Says so when the transcript could not be read, rather than showing a pane
/// that looks merely empty.
fn problem_lines(detail: &crate::model::Detail) -> Vec<Line<'static>> {
    if let Some(error) = &detail.read_error {
        return vec![
            Line::raw(""),
            Line::from(Span::styled(
                format!("transcript unreadable: {error}"),
                Style::new().fg(Color::Red),
            )),
        ];
    }
    if detail.transcript.is_none() {
        return vec![
            Line::raw(""),
            Line::from(Span::styled(
                "no transcript found for this session",
                Style::new().fg(Color::Yellow),
            )),
        ];
    }
    Vec::new()
}

/// Context use as one line: counts, a bar, the percent.
fn context_line(app: &App, session: &Session, width: u16) -> Line<'static> {
    let used = session
        .detail
        .usage
        .as_ref()
        .map(|u| u.total())
        .unwrap_or(0);
    let (limit, source) = session.context_limit(app.limits);
    let ratio = session.context_ratio(app.limits);
    let color = context_color(ratio);

    // The `~` means nobody said what the window is, so 200k is the fallback.
    let counts = format!(
        "{} / {}{}",
        tokens_short(used),
        tokens_short(limit),
        if source.is_guess() { "~" } else { "" }
    );
    let percent = format!(" {:>3.0}%", ratio * 100.0);
    let fixed = 12 + counts.chars().count() + 2 + percent.len();
    let cells = (width as usize).saturating_sub(fixed).min(30);

    let mut spans = vec![
        Span::styled(format!("{:<12}", "context"), Style::new().fg(LABEL)),
        Span::styled(counts, Style::new().fg(color)),
    ];
    if cells > 0 {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(bar(ratio, cells), Style::new().fg(color)));
    }
    spans.push(Span::styled(percent, Style::new().fg(color)));
    Line::from(spans)
}

fn draw_agents(frame: &mut Frame, app: &App, session: &Session, area: Rect) {
    let agents = &session.detail.subagents;
    if agents.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "This session has spawned no subagents.",
                Style::new().fg(LABEL),
            )),
            area,
        );
        return;
    }

    // Pinned, like the Activity readout.
    let [status, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let focused = app.focus != Focus::Sessions;
    let mut spans = vec![
        Span::styled("agents", Style::new().fg(ACCENT).bold()),
        Span::styled(
            if focused {
                format!("  {} of {}", app.agent_cursor + 1, agents.len())
            } else {
                format!("  {}", agents.len())
            },
            Style::new().fg(LABEL),
        ),
    ];
    if !focused {
        spans.push(Span::styled(
            "  enter to browse",
            Style::new().fg(Color::Gray),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), status);

    // One row per screen row, so scroll is exact.
    let width = body.width as usize;
    let height = body.height as usize;
    let mut rows: Vec<(Line, Option<usize>)> = Vec::new();
    for (index, agent) in agents.iter().enumerate() {
        rows.push((
            Line::from(vec![
                Span::styled(agent.name.clone(), Style::new().bold()),
                Span::styled(format!("  {}", agent.agent_type), Style::new().fg(ACCENT)),
                Span::styled(
                    format!("  depth {}", agent.spawn_depth),
                    Style::new().fg(LABEL),
                ),
            ]),
            Some(index),
        ));
        // The description says what the agent does.
        if !agent.description.is_empty() {
            rows.push((
                Line::from(Span::styled(
                    format!("  {}", clip(&agent.description, width.saturating_sub(2))),
                    Style::new().fg(Color::Gray),
                )),
                Some(index),
            ));
        }
        rows.push((
            Line::from(Span::styled(
                format!(
                    "  {} KiB · idle {}",
                    agent.bytes / 1024,
                    agent
                        .age_secs
                        .map(duration_short)
                        .unwrap_or_else(|| "—".into())
                ),
                Style::new().fg(LABEL),
            )),
            Some(index),
        ));
        rows.push((Line::raw(""), None));
    }

    // Keep the cursor row in the middle.
    let anchor = focused
        .then(|| rows.iter().position(|(_, a)| *a == Some(app.agent_cursor)))
        .flatten();
    let offset = anchor
        .map(|row| row.saturating_sub(height / 2))
        .unwrap_or(0)
        .min(rows.len().saturating_sub(height));

    let visible: Vec<Line> = rows
        .into_iter()
        .skip(offset)
        .take(height)
        .map(|(line, agent)| {
            if focused && agent == Some(app.agent_cursor) {
                highlight(line, width)
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(visible), body);
}

fn draw_prompt(frame: &mut Frame, session: &Session, area: Rect) {
    let mut lines = Vec::new();
    if let Some(title) = &session.detail.title {
        lines.push(Line::from(Span::styled(
            title.clone(),
            Style::new().fg(ACCENT).bold(),
        )));
        lines.push(Line::raw(""));
    }
    match &session.detail.last_prompt {
        Some(prompt) => {
            for line in prompt.lines() {
                lines.push(Line::raw(line.to_string()));
            }
        }
        None => lines.push(Line::from(Span::styled(
            "No user prompt found in the transcript tail.",
            Style::new().fg(LABEL),
        ))),
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

/// The whole-session bill, as Claude Code recorded it. It leads the pane
/// because it covers every turn, unlike everything under it.
fn cost_lines(cost: Option<&CostState>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(Span::styled(
        "session totals",
        Style::new().fg(ACCENT).bold(),
    ))];

    let Some(cost) = cost else {
        lines.push(Line::from(Span::styled(
            "no cost recorded yet",
            Style::new().fg(LABEL),
        )));
        return lines;
    };

    lines.push(label_value("cost", cost_short(cost.cost_usd)));
    lines.push(label_value(
        "lines",
        format!("+{} / -{}", cost.lines_added, cost.lines_removed),
    ));
    lines.push(label_value("api time", duration_ms_short(cost.api_ms)));
    // Retry overhead. Zero is the normal case, so the row only earns a place
    // when the session actually lost time to one.
    let retries = cost.api_ms.saturating_sub(cost.api_ms_without_retries);
    if retries > 0 {
        lines.push(label_value("retries", duration_ms_short(retries)));
    }
    lines.push(label_value("tool time", duration_ms_short(cost.tool_ms)));
    lines.push(label_value("wall time", duration_ms_short(cost.total_ms)));

    // Model ids run past the shared 12-column pad, which does not truncate, so
    // these rows carry a width of their own or the cost butts against the id.
    let pad = cost
        .models
        .iter()
        .map(|model| model.id.chars().count() + 1)
        .max()
        .unwrap_or(0)
        .max(12);
    for model in &cost.models {
        lines.push(Line::from(vec![
            Span::styled(format!("{:<pad$}", model.id), Style::new().fg(LABEL)),
            Span::raw(cost_short(model.cost_usd)),
        ]));
    }
    lines
}

fn draw_usage(frame: &mut Frame, app: &App, session: &Session, area: Rect) {
    let detail = &session.detail;
    let mut lines = vec![context_line(app, session, area.width), Line::raw("")];
    lines.extend(cost_lines(detail.cost.as_ref()));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "newest request",
        Style::new().fg(ACCENT).bold(),
    )));

    match &detail.usage {
        Some(usage) => {
            lines.push(label_value("input", tokens_short(usage.input)));
            lines.push(label_value("cache read", tokens_short(usage.cache_read)));
            lines.push(label_value(
                "cache write",
                tokens_short(usage.cache_creation),
            ));
            lines.push(label_value("output", tokens_short(usage.output)));
            lines.push(label_value("total", tokens_short(usage.total())));
            lines.push(label_value("peak seen", tokens_short(detail.usage_peak)));
        }
        None => lines.push(Line::from(Span::styled(
            "no usage recorded yet",
            Style::new().fg(LABEL),
        ))),
    }

    let totals = &detail.totals;
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        "recent activity",
        Style::new().fg(ACCENT).bold(),
    )));
    // Whole-session totals sit right above, so this block has to say which of
    // the two it is.
    lines.push(Line::from(Span::styled(
        "(transcript tail only)",
        Style::new().fg(LABEL),
    )));
    lines.push(label_value(
        "messages",
        format!(
            "{} assistant · {} user",
            totals.assistant_messages, totals.user_messages
        ),
    ));
    lines.push(label_value("output", tokens_short(totals.output_tokens)));
    lines.push(label_value(
        "thinking",
        tokens_short(totals.thinking_tokens),
    ));
    lines.push(label_value(
        "cache write",
        tokens_short(totals.cache_creation_tokens),
    ));
    lines.push(label_value("web search", totals.web_searches.to_string()));
    if let Some(tier) = &detail.service_tier {
        lines.push(label_value("tier", tier.clone()));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}
