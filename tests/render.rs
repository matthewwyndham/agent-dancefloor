//! Drives the real render path over a test backend.
//!
//! ratatui's layout helpers panic when a fixed-size region cannot fit, so a new
//! panel with an unguarded `Constraint::Length` breaks the app on a small
//! terminal and nowhere else. These sizes are the ones that would catch it.

use std::path::PathBuf;
use std::time::Duration;

use dancefloor::app::{App, Focus, Sort, Tab};
use dancefloor::model::{
    Activity, ClientKind, ContextUsage, CostState, Detail, Driver, Limits, ModelCost, ProcStat,
    PullRequest, Session, Status, Subagent, TailTotals, Trace, TraceKind, Turn, Worktree,
};
use dancefloor::ui;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::Terminal;

const SIZES: [(u16, u16); 6] = [(20, 8), (40, 12), (80, 24), (120, 40), (200, 60), (1, 1)];

fn populated_session() -> Session {
    Session {
        client: ClientKind::Claude,
        pid: 4242,
        session_id: "00000000-0000-4000-8000-000000000000".into(),
        cwd: PathBuf::from("/Users/someone/code/dancefloor"),
        name: "dancefloor-be".into(),
        status: Status::Busy,
        version: "2.1.237".into(),
        kind: "interactive".into(),
        entrypoint: "cli".into(),
        started_at_ms: App::now_ms() - 90_000,
        status_updated_at_ms: App::now_ms() - 5_000,
        proc: Some(ProcStat {
            rss_kib: 431_792,
            cpu_percent: 7.3,
        }),
        configured_model: None,
        detail: Detail {
            transcript: Some(PathBuf::from("/tmp/transcript.jsonl")),
            transcript_age_secs: Some(12),
            model: Some("claude-opus-5".into()),
            effort: Some("high".into()),
            service_tier: Some("standard".into()),
            usage: Some(ContextUsage {
                input: 2,
                cache_read: 104_287,
                cache_creation: 743,
                output: 811,
            }),
            usage_peak: 120_000,
            // No `[1m]` id here: the window tests start from a session nothing
            // has widened yet.
            cost: Some(CostState {
                cost_usd: 1.221_733,
                lines_added: 214,
                lines_removed: 37,
                api_ms: 132_206,
                api_ms_without_retries: 132_181,
                tool_ms: 2_219,
                total_ms: 366_380,
                models: vec![
                    ModelCost {
                        id: "claude-opus-5".into(),
                        cost_usd: 1.220_764,
                    },
                    ModelCost {
                        id: "claude-haiku-4-5-20251001".into(),
                        cost_usd: 0.000_969,
                    },
                ],
            }),
            totals: TailTotals {
                assistant_messages: 86,
                user_messages: 50,
                output_tokens: 40_000,
                thinking_tokens: 1_200,
                cache_creation_tokens: 9_000,
                web_searches: 2,
            },
            title: Some("Add the subagents pane".into()),
            git_branch: Some("main".into()),
            permission_mode: Some("auto".into()),
            mode: Some("normal".into()),
            worktree: Some(Worktree {
                name: "fix/thing".into(),
                branch: "worktree-fix+thing".into(),
                original_branch: "main".into(),
                path: "/Users/someone/code/web-shop/.claude/worktrees/fix+thing".into(),
            }),
            pull_request: Some(PullRequest {
                number: 863,
                url: "https://github.com/example/repo/pull/863".into(),
                repository: "example/repo".into(),
            }),
            last_prompt: Some("add a pane for subagents".into()),
            activity: Activity {
                recap: Some("Added the pane and wired its key. Next: run the tests.".into()),
                driver: Some(Driver::Skill("pstack:poteto-mode".into())),
                last_turn: Some(Turn {
                    duration_ms: 418_374,
                    messages: 135,
                }),
                trace: vec![
                    Trace::tool(
                        "Edit",
                        String::new(),
                        "/Users/someone/code/dancefloor/src/ui/activity.rs",
                    ),
                    Trace::tool(
                        "Bash",
                        "Run the test suite",
                        "cargo test --quiet 2>&1 | tail -20",
                    ),
                ],
                files: vec![PathBuf::from(
                    "/Users/someone/code/dancefloor/src/ui/activity.rs",
                )],
            },
            subagents: vec![Subagent {
                name: "code-review".into(),
                agent_type: "general-purpose".into(),
                description: "/code-review".into(),
                spawn_depth: 1,
                age_secs: Some(240),
                bytes: 18_432,
                client: None,
                session_id: None,
                transcript: None,
            }],
            read_error: None,
        },
    }
}

fn app_with(sessions: Vec<Session>) -> App {
    let mut app = App::new(
        PathBuf::from("/nonexistent"),
        Duration::from_secs(2),
        Limits::default(),
    );
    app.sessions = sessions;
    app
}

fn render(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal.draw(|frame| ui::draw(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            if let Some(cell) = buffer.cell((x, y)) {
                out.push_str(cell.symbol());
            }
        }
        out.push('\n');
    }
    out
}

#[test]
fn renders_every_pane_at_every_size() {
    let app_states = [
        app_with(Vec::new()),
        app_with(vec![populated_session()]),
        app_with(vec![populated_session(), populated_session()]),
    ];

    for mut app in app_states {
        for tab in Tab::ALL {
            app.tab = tab;
            // Focus decides what the pane draws, so each state is its own size
            // sweep. The open tool call is a popup sized off the terminal.
            for focus in [Focus::Sessions, Focus::Pane, Focus::Trace, Focus::Filter] {
                app.focus = focus;
                for (width, height) in SIZES {
                    render(&app, width, height);
                }
            }
        }
    }
}

/// A session with more tool calls than the pane has rows, so scrolling has
/// something to do.
fn busy_session(calls: usize) -> Session {
    let mut session = populated_session();
    session.detail.activity.trace = (0..calls)
        .map(|index| {
            Trace::tool(
                "Bash",
                format!("step {index}"),
                format!("cargo run -- --step {index}"),
            )
        })
        .collect();
    session
}

#[test]
fn a_tool_row_shows_the_summary_and_the_command() {
    let mut app = app_with(vec![populated_session()]);
    app.tab = Tab::Activity;

    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("Run the test suite"),
        "summary missing:\n{screen}"
    );
    assert!(
        screen.contains("cargo test --quiet"),
        "command missing:\n{screen}"
    );
}

#[test]
fn focusing_the_pane_scrolls_the_list_under_the_cursor() {
    let mut app = app_with(vec![busy_session(200)]);
    app.tab = Tab::Activity;

    let screen = render(&app, 140, 24);
    assert!(screen.contains("trace  200"), "count missing:\n{screen}");
    assert!(
        screen.contains("enter to browse"),
        "hint missing:\n{screen}"
    );
    assert!(
        screen.contains("step 199"),
        "newest call missing:\n{screen}"
    );

    // Taller, because the focused pane gives rows to the preview.
    app.focus = Focus::Pane;
    let screen = render(&app, 140, 32);
    assert!(screen.contains("1 of 200"), "position missing:\n{screen}");
    assert!(
        screen.contains("Next: run the tests"),
        "recap gone:\n{screen}"
    );

    for _ in 0..80 {
        app.select_next_trace();
    }
    let screen = render(&app, 140, 32);
    // The readout is pinned, so it survives the scroll that took the recap.
    assert!(screen.contains("81 of 200"), "position missing:\n{screen}");
    assert!(
        !screen.contains("Next: run the tests"),
        "header did not scroll away:\n{screen}"
    );
    assert!(screen.contains("step 119"), "cursor row missing:\n{screen}");
}

/// Browsing the trace shows the full text, newlines kept, at the bottom.
#[test]
fn the_focused_trace_previews_at_the_bottom() {
    let mut session = populated_session();
    session.detail.activity.trace = vec![Trace::text(
        TraceKind::Thinking,
        "first thought\nsecond thought",
    )];
    let mut app = app_with(vec![session]);
    app.tab = Tab::Activity;

    let screen = render(&app, 120, 30);
    assert!(
        !screen.contains(" thinking ─"),
        "preview while unfocused:\n{screen}"
    );

    app.focus = Focus::Pane;
    let screen = render(&app, 120, 30);
    let rows: Vec<&str> = screen.lines().collect();
    // Header, preview borders and lines, footer: the text sits near the end.
    let tail = rows[rows.len() - 5..].join("\n");
    assert!(tail.contains("first thought"), "preview missing:\n{screen}");
    assert!(tail.contains("second thought"), "newline lost:\n{screen}");
    // The row itself is flattened to one line.
    assert!(
        screen.contains("first thought second thought"),
        "row not flattened:\n{screen}"
    );
}

/// The cursor has to be visible, not merely tracked. This reads the cell colours
/// back out, because a selection that renders in the default background is the
/// same as no selection at all.
#[test]
fn the_cursor_row_is_drawn_as_a_selected_row() {
    let mut app = app_with(vec![busy_session(40)]);
    app.tab = Tab::Activity;

    assert!(
        selection_bg(&app, "step 39").is_none(),
        "unfocused pane must not draw a cursor"
    );

    app.focus = Focus::Pane;
    assert_eq!(selection_bg(&app, "step 39"), Some(Color::Indexed(238)));
    assert!(
        selection_bg(&app, "step 38").is_none(),
        "only the cursor row is selected"
    );

    app.select_next_trace();
    assert_eq!(selection_bg(&app, "step 38"), Some(Color::Indexed(238)));
}

/// The background of the row holding `needle`, or None when it is the default.
fn selection_bg(app: &App, needle: &str) -> Option<Color> {
    let (width, height) = (140u16, 30u16);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal.draw(|frame| ui::draw(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer().clone();

    for y in 0..height {
        let mut row = String::new();
        for x in 0..width {
            row.push_str(buffer.cell((x, y)).expect("cell").symbol());
        }
        if !row.contains(needle) {
            continue;
        }
        let bg = buffer
            .cell((row.find(needle).unwrap() as u16, y))
            .unwrap()
            .bg;
        return (bg != Color::Reset).then_some(bg);
    }
    panic!("no row contains {needle}");
}

#[test]
fn the_cursor_stops_at_both_ends_of_the_list() {
    let mut app = app_with(vec![busy_session(3)]);
    app.focus = Focus::Pane;

    app.select_previous_trace();
    assert_eq!(app.trace_cursor, 0);
    for _ in 0..10 {
        app.select_next_trace();
    }
    assert_eq!(app.trace_cursor, 2);
}

#[test]
fn an_open_trace_shows_the_command_in_full() {
    let mut session = populated_session();
    let long = format!("cargo test {}", "--verbose ".repeat(30));
    session.detail.activity.trace = vec![Trace::tool("Bash", "Run the suite loudly", long.clone())];

    let mut app = app_with(vec![session]);
    app.tab = Tab::Activity;
    app.focus = Focus::Pane;

    // The row has space for one line of it, so the row is cut.
    let screen = render(&app, 90, 30);
    assert!(!screen.contains(&long), "row was not cut:\n{screen}");

    app.open_trace();
    let screen = render(&app, 90, 30);
    assert!(
        screen.contains("Run the suite loudly"),
        "summary missing:\n{screen}"
    );
    assert!(screen.contains("y copy"), "copy hint missing:\n{screen}");
    // Wrapped across the popup, so the tail is what proves it is all there.
    assert!(
        screen.contains("--verbose --verbose"),
        "command not shown in full:\n{screen}"
    );
}

/// Esc walks back out one level at a time rather than quitting from inside.
#[test]
fn focus_moves_in_and_back_out() {
    let mut app = app_with(vec![busy_session(3)]);
    assert_eq!(app.focus, Focus::Sessions);

    app.focus_pane();
    assert_eq!(app.focus, Focus::Pane);
    app.open_trace();
    assert_eq!(app.focus, Focus::Trace);
    app.close_trace();
    assert_eq!(app.focus, Focus::Pane);
    app.focus_sessions();
    assert_eq!(app.focus, Focus::Sessions);
}

/// Moving to another session must not carry the old session's cursor across.
#[test]
fn changing_session_resets_the_trace_cursor() {
    let mut app = app_with(vec![busy_session(50), busy_session(50)]);
    app.focus = Focus::Pane;
    for _ in 0..20 {
        app.select_next_trace();
    }
    assert_eq!(app.trace_cursor, 20);

    app.select_next();
    assert_eq!(app.trace_cursor, 0);
}

#[test]
fn renders_help_overlay_at_every_size() {
    let mut app = app_with(vec![populated_session()]);
    app.show_help = true;
    for (width, height) in SIZES {
        render(&app, width, height);
    }
}

#[test]
fn detail_pane_shows_the_session_facts() {
    let app = app_with(vec![populated_session()]);
    let screen = render(&app, 140, 40);

    assert!(screen.contains("dancefloor-be"), "name missing:\n{screen}");
    assert!(screen.contains("claude-opus-5"), "model missing:\n{screen}");
    assert!(screen.contains("#863"), "pr missing:\n{screen}");
    assert!(screen.contains("main"), "branch missing:\n{screen}");
    // 105_843 of an inferred 200k window, and the ~ must say it was inferred.
    assert!(
        screen.contains("105k / 200k~"),
        "context missing:\n{screen}"
    );
    assert!(
        screen.contains("53%"),
        "context percentage missing:\n{screen}"
    );
}

/// The bug this guards: a 1M session under 200k of usage was measured against
/// the standard window, so 169k read as 85% in alarm red instead of 17%.
#[test]
fn a_long_window_is_believed_before_usage_proves_it() {
    let mut session = populated_session();
    session.detail.usage = Some(ContextUsage {
        input: 2,
        cache_read: 163_349,
        cache_creation: 5_805,
        output: 300,
    });
    session.detail.usage_peak = 169_456;

    // Nothing names the window yet, so the pane says 200k and marks it a guess.
    let app = app_with(vec![session.clone()]);
    let screen = render(&app, 140, 40);
    assert!(screen.contains("169k / 200k~"), "guess missing:\n{screen}");
    assert!(
        screen.contains("85%"),
        "guess percentage missing:\n{screen}"
    );

    // A cost-state line billed this model at [1m], so the guess is over.
    session.detail.cost = Some(CostState {
        models: vec![ModelCost {
            id: "claude-opus-5[1m]".into(),
            cost_usd: 1.220_764,
        }],
        ..Default::default()
    });
    let app = app_with(vec![session.clone()]);
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("169k / 1.0M"),
        "recorded missing:\n{screen}"
    );
    assert!(
        !screen.contains("1.0M~"),
        "recorded still a guess:\n{screen}"
    );
    assert!(screen.contains("17%"), "recorded percentage:\n{screen}");

    // Settings alone carry the same weight once the family matches.
    session.detail.cost = Some(CostState {
        models: vec![ModelCost {
            id: "claude-opus-5".into(),
            cost_usd: 1.220_764,
        }],
        ..Default::default()
    });
    session.configured_model = Some("opus[1m]".into());
    let app = app_with(vec![session.clone()]);
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("169k / 1.0M"),
        "configured missing:\n{screen}"
    );

    // ...but not for a session that moved to another model.
    session.detail.model = Some("claude-sonnet-5".into());
    let app = app_with(vec![session]);
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("169k / 200k~"),
        "sonnet wrongly widened:\n{screen}"
    );
}

/// The pane has to carry a session with no recap, which is most of them.
#[test]
fn the_activity_pane_shows_the_live_stream() {
    let mut app = app_with(vec![populated_session()]);
    app.tab = Tab::Activity;

    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("Next: run the tests"),
        "recap missing:\n{screen}"
    );
    assert!(
        screen.contains("pstack:poteto-mode"),
        "driver missing:\n{screen}"
    );
    assert!(screen.contains("135 messages"), "turn missing:\n{screen}");
    // Newest first, so the Bash call sits above the Edit that preceded it.
    let bash = screen.find("Run the test suite").expect("bash call");
    let edit = screen.find("Edit ").expect("edit call");
    assert!(bash < edit, "tools not newest first:\n{screen}");
    // The edited file is shown relative to the session's own directory.
    assert!(
        screen.contains("src/ui/activity.rs"),
        "file missing:\n{screen}"
    );

    let mut bare = populated_session();
    bare.detail.activity.recap = None;
    let mut app = app_with(vec![bare]);
    app.tab = Tab::Activity;
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("Run the test suite"),
        "pane empty without a recap:\n{screen}"
    );
}

#[test]
fn an_activity_free_session_says_so() {
    let mut session = populated_session();
    session.detail.activity = Activity::default();
    let mut app = app_with(vec![session]);
    app.tab = Tab::Activity;

    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("Nothing recorded"),
        "hint missing:\n{screen}"
    );
}

#[test]
fn the_usage_pane_shows_the_whole_session_bill() {
    let mut app = app_with(vec![populated_session()]);
    app.tab = Tab::Usage;

    let screen = render(&app, 140, 40);
    assert!(screen.contains("session totals"), "block missing:\n{screen}");
    assert!(screen.contains("cost        $1.22"), "cost missing:\n{screen}");
    assert!(
        screen.contains("+214 / -37"),
        "lines changed missing:\n{screen}"
    );
    // The split is the point: 2m12s of it was the API, 2s the tools.
    assert!(
        screen.contains("api time    2m12s"),
        "api time missing:\n{screen}"
    );
    assert!(
        screen.contains("tool time   2s"),
        "tool time missing:\n{screen}"
    );
    assert!(
        screen.contains("wall time   6m6s"),
        "wall time missing:\n{screen}"
    );
    // The retry row is 132_206 less 132_181, and only appears when it is not 0.
    assert!(
        screen.contains("retries     25ms"),
        "retry row missing:\n{screen}"
    );
    // A model id is longer than the shared pad, so the cost needs its own column.
    assert!(
        screen.contains("claude-haiku-4-5-20251001 $0.0010"),
        "model row ran into its cost:\n{screen}"
    );
}

#[test]
fn a_session_with_no_cost_state_says_so() {
    let mut session = populated_session();
    session.detail.cost = None;
    let mut app = app_with(vec![session]);
    app.tab = Tab::Usage;

    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("no cost recorded yet"),
        "empty hint missing:\n{screen}"
    );
    assert!(screen.contains("newest request"), "pane cut short:\n{screen}");
}

/// A fleet with no cost data must show no total at all. A $0.00 there would
/// read as a free fleet rather than an unmeasured one.
#[test]
fn the_header_totals_spend_only_when_something_reported_it() {
    let app = app_with(vec![populated_session(), populated_session()]);
    let screen = render(&app, 140, 40);
    assert!(screen.contains("spend $2.44"), "fleet spend missing:\n{screen}");

    let mut free = populated_session();
    free.detail.cost = None;
    let app = app_with(vec![free.clone(), free]);
    let screen = render(&app, 140, 40);
    assert!(!screen.contains("spend"), "spend shown with no data:\n{screen}");
    assert!(!screen.contains("$0.00"), "a total was invented:\n{screen}");
}

/// A session that recorded no cost sinks below every session that did, and the
/// ones that tie hold their order by name across a refresh.
#[test]
fn the_cost_sort_ranks_by_spend() {
    let priced = |name: &str, usd: Option<f64>| {
        let mut session = populated_session();
        session.name = name.into();
        session.detail.cost = usd.map(|cost_usd| CostState {
            cost_usd,
            ..Default::default()
        });
        session
    };

    let mut app = app_with(vec![
        priced("zeta", None),
        priced("alpha", Some(0.10)),
        priced("beta", None),
        priced("gamma", Some(9.50)),
    ]);

    // Reached from context, which is where the cycle puts it.
    app.sort = Sort::Context;
    app.cycle_sort();
    assert_eq!(app.sort, Sort::Cost);

    let order: Vec<&str> = app.sessions.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(order, vec!["gamma", "alpha", "beta", "zeta"]);
}

#[test]
fn empty_state_explains_itself_rather_than_showing_a_blank_pane() {
    let app = app_with(Vec::new());
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("No live sessions"),
        "empty hint missing:\n{screen}"
    );
}

fn agent(index: usize, transcript: Option<PathBuf>) -> Subagent {
    Subagent {
        name: format!("agent {index}"),
        agent_type: "Explore".into(),
        description: format!("look into part {index}"),
        spawn_depth: 1,
        age_secs: Some(index as u64),
        bytes: 2048,
        client: None,
        session_id: None,
        transcript,
    }
}

#[test]
fn the_agents_pane_scrolls_under_the_cursor() {
    let mut session = populated_session();
    session.detail.subagents = (0..40).map(|i| agent(i, None)).collect();
    let mut app = app_with(vec![session]);
    app.tab = Tab::Agents;

    let screen = render(&app, 140, 24);
    assert!(screen.contains("agents  40"), "count missing:\n{screen}");
    assert!(
        screen.contains("agent 0 "),
        "first agent missing:\n{screen}"
    );

    app.focus_pane();
    for _ in 0..30 {
        app.cursor_down();
    }
    assert_eq!(app.agent_cursor, 30);
    let screen = render(&app, 140, 24);
    assert!(screen.contains("31 of 40"), "position missing:\n{screen}");
    assert!(screen.contains("agent 30"), "cursor row missing:\n{screen}");
    assert!(
        !screen.contains("agent 0 "),
        "list did not scroll:\n{screen}"
    );
    assert_eq!(selection_bg(&app, "agent 30"), Some(Color::Indexed(238)));

    for _ in 0..30 {
        app.cursor_down();
    }
    assert_eq!(app.agent_cursor, 39, "cursor ran past the end");
}

#[test]
fn enter_on_an_agent_opens_its_thread() {
    let log = std::env::temp_dir().join(format!("dancefloor-thread-{}.jsonl", std::process::id()));
    let lines = [
        r#"{"type":"user","isSidechain":true,"agentId":"a1","message":{"content":"find the bug"}}"#,
        r#"{"type":"assistant","isSidechain":true,"agentId":"a1","message":{"content":[{"type":"thinking","thinking":"check the parser"},{"type":"tool_use","name":"Grep","input":{"pattern":"fn parse"}}]}}"#,
    ];
    let mut text = lines.join("\n");
    std::fs::write(&log, &text).expect("write log");

    let mut session = populated_session();
    session.detail.subagents = vec![agent(0, Some(log.clone()))];
    let mut app = app_with(vec![session]);
    app.tab = Tab::Agents;
    app.focus_pane();
    app.open_selected();
    assert_eq!(app.focus, Focus::Thread);

    let screen = render(&app, 120, 30);
    for needle in ["find the bug", "check the parser", "Grep", "fn parse"] {
        assert!(screen.contains(needle), "{needle} missing:\n{screen}");
    }

    // A live log grows; the open thread follows.
    for i in 0..60 {
        text.push_str(&format!(
            "\n{{\"type\":\"assistant\",\"isSidechain\":true,\"agentId\":\"a1\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"reply {i}\"}}]}}}}"
        ));
    }
    std::fs::write(&log, &text).expect("grow log");
    app.refresh();
    app.thread_end();
    let screen = render(&app, 120, 30);
    assert!(screen.contains("reply 59"), "end not shown:\n{screen}");
    assert!(
        !screen.contains("find the bug"),
        "did not scroll:\n{screen}"
    );

    app.thread_home();
    app.scroll_thread(-5);
    let screen = render(&app, 120, 30);
    assert!(screen.contains("find the bug"), "top not shown:\n{screen}");

    app.close_thread();
    assert_eq!(app.focus, Focus::Pane);
    assert!(app.thread.is_none());
    let _ = std::fs::remove_file(&log);
}

#[test]
fn renders_an_open_thread_at_every_size() {
    let log = std::env::temp_dir().join(format!("dancefloor-sizes-{}.jsonl", std::process::id()));
    std::fs::write(
        &log,
        r#"{"type":"user","message":{"content":"a prompt long enough to wrap at the smaller sizes"}}"#,
    )
    .expect("write log");
    let mut session = populated_session();
    session.detail.subagents = vec![agent(0, Some(log.clone()))];
    let mut app = app_with(vec![session]);
    app.tab = Tab::Agents;
    app.focus_pane();
    app.open_selected();
    for (width, height) in SIZES {
        render(&app, width, height);
    }
    let _ = std::fs::remove_file(&log);
}

/// The filter keeps matching rows only.
#[test]
fn the_filter_narrows_the_trace() {
    let mut session = busy_session(3);
    session
        .detail
        .activity
        .trace
        .push(Trace::text(TraceKind::Reply, "All green now"));
    let mut app = app_with(vec![session]);

    app.start_filter();
    assert_eq!(app.tab, Tab::Activity);
    assert_eq!(app.focus, Focus::Filter);
    for letter in "type:reply".chars() {
        app.filter_push(letter);
    }
    assert_eq!(app.visible_trace().len(), 1);
    let screen = render(&app, 120, 30);
    assert!(screen.contains("All green now"), "reply missing:\n{screen}");
    assert!(!screen.contains("step 1"), "tool row kept:\n{screen}");
    assert!(screen.contains("/type:reply"), "query missing:\n{screen}");

    app.clear_filter();
    for letter in "step 2".chars() {
        app.filter_push(letter);
    }
    app.keep_filter();
    assert_eq!(app.focus, Focus::Pane);
    assert_eq!(app.selected_trace().map(|t| t.summary.as_str()), Some("step 2"));

    app.clear_filter();
    assert_eq!(app.visible_trace().len(), 4);
}

#[test]
fn a_filter_with_no_match_says_so() {
    let mut app = app_with(vec![busy_session(3)]);
    app.start_filter();
    for letter in "nothing-like-this".chars() {
        app.filter_push(letter);
    }
    assert!(app.selected_trace().is_none());
    let screen = render(&app, 120, 30);
    assert!(screen.contains("No trace matches"), "notice missing:\n{screen}");
}

#[test]
fn the_list_shows_the_title_not_the_registry_name() {
    let app = app_with(vec![populated_session()]);
    let screen = render(&app, 120, 30);
    assert!(screen.contains("[CL] Add the sub"), "title missing:\n{screen}");
}

#[test]
fn a_nameless_session_shows_its_directory() {
    let mut session = populated_session();
    session.client = ClientKind::Codex;
    session.name.clear();
    session.detail.title = None;
    let app = app_with(vec![session]);
    let screen = render(&app, 120, 30);
    assert!(screen.contains("[CX] dancefloor"), "dir missing:\n{screen}");
}

#[test]
fn every_tab_fits_at_sixty_columns() {
    let app = app_with(vec![populated_session()]);
    let screen = render(&app, 60, 30);
    assert!(screen.contains("Activity"), "tab clipped:\n{screen}");
}

#[test]
fn a_narrow_screen_stacks_the_list_above_the_pane() {
    let app = app_with(vec![populated_session()]);
    let screen = render(&app, 70, 30);
    let lines: Vec<&str> = screen.lines().collect();
    let list = lines.iter().position(|l| l.contains("Sessions")).expect("list");
    let tabs = lines.iter().position(|l| l.contains("Detail")).expect("tabs");
    assert!(list < tabs, "not stacked:\n{screen}");
}

#[test]
fn arrows_step_through_open_traces() {
    let mut session = populated_session();
    session.detail.activity.trace = vec![
        Trace::tool("Bash", "older call", "echo older"),
        Trace::tool("Bash", "newer call", "echo newer"),
    ];
    let mut app = app_with(vec![session]);
    app.tab = Tab::Activity;
    app.focus = Focus::Pane;
    app.open_trace();
    assert!(render(&app, 90, 30).contains("echo newer"));

    app.step_trace(1);
    let screen = render(&app, 90, 30);
    assert!(screen.contains("echo older"), "did not step:\n{screen}");
    assert!(screen.contains("2 of 2"), "position missing:\n{screen}");
}

#[test]
fn an_empty_filter_explains_the_syntax() {
    let mut app = app_with(vec![busy_session(3)]);
    app.start_filter();
    let screen = render(&app, 120, 40);
    assert!(screen.contains("type:bash"), "guide missing:\n{screen}");
    assert!(screen.contains("traces with these words"), "guide missing:\n{screen}");
}

#[test]
fn explorer_opens_from_the_session_list_and_from_a_thread() {
    let dir = std::env::temp_dir().join(format!("dancefloor-explorer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let log = dir.join("main.jsonl");
    std::fs::write(
        &log,
        r#"{"type":"user","message":{"content":"ship the explorer"}}"#,
    )
    .expect("write log");

    let mut session = populated_session();
    session.detail.transcript = Some(log.clone());
    session.detail.subagents = vec![agent(0, Some(log.clone()))];
    let mut app = app_with(vec![session]);

    app.open_explorer();
    let page = app.pending_browser.take().expect("page queued");
    let html = std::fs::read_to_string(&page).expect("read page");
    assert!(html.contains("ship the explorer"), "prompt missing from page");

    // From an open thread, too.
    app.tab = Tab::Agents;
    app.focus_pane();
    app.open_selected();
    assert_eq!(app.focus, Focus::Thread);
    app.open_explorer();
    assert!(app.pending_browser.is_some(), "no page from the thread");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn explorer_without_a_log_says_so() {
    let mut session = populated_session();
    session.detail.transcript = None;
    let mut app = app_with(vec![session]);
    app.open_explorer();
    assert!(app.pending_browser.is_none());
    assert_eq!(app.notice.as_deref(), Some("no log for this session"));
}
