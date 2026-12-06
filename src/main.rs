//! 부하 테스트 CLI. 흐름: cli(옵션) → config(설정 병합) → app(시작·종료) → runner(요청) → report/logfile(집계·로그)
//! 인자 없이 실행하면 tui(설정 화면)가 뜬다.
#[macro_use]
mod util;
mod app;
mod cli;
mod config;
mod logfile;
mod report;
mod runner;
mod spool;
mod tui;

use clap::Parser;
use cli::Args;
use std::io::IsTerminal;

#[tokio::main]
async fn main() {
    // 인자 없이 터미널에서 실행하면 TUI
    let code = if std::env::args_os().len() == 1 && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        tui::run().await
    } else {
        cli().await
    };
    if code != 0 { std::process::exit(code); }
}

/// 인자 기반 실행. 종료 코드를 돌려준다.
async fn cli() -> i32 {
    let a = Args::parse();
    if let Some(p) = &a.template {
        config::write_new(p, &config::template());
        return 0;
    }
    let scns = config::load(&a);
    if let Some(p) = &a.save {
        if scns.len() > 1 { util::die("--save는 -f 하나일 때만 쓸 수 있습니다"); }
        config::write_new(p, &config::to_cfg(&scns[0]));
        return 0;
    }
    if a.dry_run {
        app::dry_run(&a, &scns);
        return 0;
    }
    util::set_json_mode(a.json);
    app::announce(&scns);
    app::finish(&a, app::begin(&scns)).await
}
