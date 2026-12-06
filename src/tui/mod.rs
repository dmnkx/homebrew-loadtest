//! 인자 없이 실행하면 뜨는 TUI: 설정 폼 → 진행 화면 → (터미널로 돌아가) 결과 출력 → 다시 폼
mod form;

use crate::{app::{self, Running}, cli::Args};
use clap::Parser;
use form::{Action, Form, Kind};
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Cell, Gauge, Paragraph, Row, Table, TableState, Wrap},
    DefaultTerminal, Frame,
};
use std::{sync::atomic::Ordering, time::Duration};

fn form_loop(term: &mut DefaultTerminal, form: &mut Form) -> std::io::Result<Action> {
    loop {
        term.draw(|f| draw_form(f, form))?;
        if !event::poll(Duration::from_millis(200))? { continue; }
        let Event::Key(k) = event::read()? else { continue };
        if k.kind != KeyEventKind::Press { continue; }
        if let Some(action) = form.on_key(k) { return Ok(action); }
    }
}

fn draw_form(f: &mut Frame, form: &Form) {
    let [head, body, foot] = Layout::vertical([Constraint::Length(3), Constraint::Min(5), Constraint::Length(4)]).areas(f.area());
    f.render_widget(Paragraph::new("JSON 설정 없이도 여기서 값을 채워 바로 실행할 수 있습니다").block(Block::bordered().title(" loadtest ")), head);

    let mut rows: Vec<Row> = form.fields.iter().enumerate().map(|(i, fl)| {
        let value = match fl.kind {
            Kind::Text if i == form.sel => format!("{}█", fl.text),
            Kind::Text => fl.text.clone(),
            Kind::Toggle => (if fl.on { "[x]" } else { "[ ]" }).to_string(),
        };
        Row::new([
            Cell::from(Span::styled(fl.label, Style::new().bold())),
            Cell::from(value),
            Cell::from(Span::styled(fl.hint, Style::new().dark_gray())),
        ])
    }).collect();
    rows.push(Row::new([Cell::from(Span::styled("▶ 실행", Style::new().green().bold())), Cell::from("Enter 또는 Ctrl+R"), Cell::from("")]));
    let table = Table::new(rows, [Constraint::Length(20), Constraint::Min(24), Constraint::Percentage(40)])
        .block(Block::bordered().title(" 설정 "))
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("> ");
    f.render_stateful_widget(table, body, &mut TableState::default().with_selected(Some(form.sel)));

    let help = Line::from("↑↓/Tab 이동   Enter 다음 칸   Space 토글   Ctrl+U 칸 지우기   Ctrl+S 저장   Ctrl+R 실행   Esc 종료");
    let msg = Line::styled(form.msg.clone(), Style::new().yellow().bold());
    f.render_widget(Paragraph::new(vec![help, msg]).wrap(Wrap { trim: true }).block(Block::bordered()), foot);
}

/// true 면 사용자가 중단한 것
fn progress_loop(term: &mut DefaultTerminal, run: &Running) -> std::io::Result<bool> {
    loop {
        term.draw(|f| draw_progress(f, run))?;
        if run.all_finished() { return Ok(false); }
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(k) = event::read()? {
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                if k.kind == KeyEventKind::Press && (k.code == KeyCode::Esc || (ctrl && k.code == KeyCode::Char('c'))) {
                    return Ok(true);
                }
            }
        }
    }
}

fn draw_progress(f: &mut Frame, run: &Running) {
    let (s, p) = (&run.scns[0], &run.progress[0]);
    let (done, fail) = (p.done.load(Ordering::Relaxed), p.fail.load(Ordering::Relaxed));
    let elapsed = run.start.elapsed();
    let ratio = match s.duration {
        Some(d) => elapsed.as_secs_f64() / d as f64,
        None => done as f64 / s.count as f64,
    }.clamp(0.0, 1.0);
    let total = s.duration.map_or_else(|| format!("{}건", s.count), |d| format!("{d}초"));
    let [head, gauge, stats, foot] = Layout::vertical([Constraint::Length(3), Constraint::Length(3), Constraint::Min(4), Constraint::Length(3)]).areas(f.area());
    f.render_widget(Paragraph::new(format!("{} {}", s.method, s.url)).block(Block::bordered().title(" 실행 중 ")), head);
    f.render_widget(Gauge::default().block(Block::bordered().title(" 진행 ")).gauge_style(Style::new().green()).ratio(ratio).label(format!("{:.0}%  (목표 {total})", ratio * 100.0)), gauge);
    let lines = vec![
        Line::from(format!("완료   {done}")),
        Line::from(format!("성공   {}", done - fail)),
        Line::styled(format!("실패   {fail}"), if fail > 0 { Style::new().red() } else { Style::new() }),
        Line::from(format!("경과   {:.1}초   처리량 {:.0} req/s   동시 {}", elapsed.as_secs_f64(), done as f64 / elapsed.as_secs_f64().max(0.001), s.workers())),
    ];
    f.render_widget(Paragraph::new(lines).block(Block::bordered().title(" 실시간 ")), stats);
    f.render_widget(Paragraph::new("Esc / Ctrl+C: 중단 (결과 없이 설정 화면으로)").block(Block::bordered()), foot);
}

/// TUI 한 세션. 종료 코드를 돌려준다.
pub async fn run() -> i32 {
    let mut form = Form::new();
    let args = Args::parse_from(["loadtest"]);
    loop {
        let mut term = ratatui::init();
        let scn = match form_loop(&mut term, &mut form) {
            Ok(Action::Run(s)) => s,
            _ => { ratatui::restore(); return 0; }
        };
        let scns = vec![scn];
        let running = app::begin(&scns);
        let aborted = progress_loop(&mut term, &running).unwrap_or(true);
        ratatui::restore(); // 결과는 일반 터미널에 출력해서 스크롤백에 남긴다
        if aborted {
            running.abort();
            form.msg = "중단했습니다".into();
            continue;
        }
        let code = app::finish(&args, running).await;
        say!("\n[Enter] 설정 화면으로 돌아가기    [q + Enter] 종료");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if line.trim().eq_ignore_ascii_case("q") { return code; }
    }
}
