//! 실행 흐름: 설정 → 시작(begin) → 완료 대기와 결과 출력(finish). CLI 와 TUI 가 함께 쓴다.
use crate::{cli::Args, config::{self, Scn}, report, runner::{self, Progress, Rec}};
use chrono::{DateTime, Local};
use std::{sync::Arc, time::Instant};
use tokio::{sync::Barrier, task::JoinHandle};

/// --dry-run: 요청 없이 병합된 최종 설정만 JSON 으로 출력
pub fn dry_run(a: &Args, scns: &[Scn]) {
    let items: Vec<_> = scns.iter().map(|s| {
        runner::validate(s);
        serde_json::json!({
            "name": s.name,
            "mode": s.duration.map_or_else(|| format!("count {}", s.count), |d| format!("duration {d}s")),
            "workers": s.workers(),
            "resolved": config::to_cfg(s),
        })
    }).collect();
    let out = serde_json::json!({ "dry_run": true, "will_log": !a.no_log, "scenarios": items });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

/// 실행 중인 시나리오들. tui 가 진행 상황을 보려고 progress 를 읽는다.
pub struct Running<'a> {
    pub scns: &'a [Scn],
    pub progress: Vec<Arc<Progress>>,
    pub start: Instant,
    handles: Vec<Vec<JoinHandle<Vec<Rec>>>>,
    wall0: DateTime<Local>,
}

impl Running<'_> {
    pub fn abort(&self) {
        for h in self.handles.iter().flatten() { h.abort(); }
    }

    pub fn all_finished(&self) -> bool {
        self.handles.iter().flatten().all(|h| h.is_finished())
    }
}

/// 시작 안내 한 줄씩 (CLI 전용. TUI 는 화면을 쓰고 있어서 찍지 않는다)
pub fn announce(scns: &[Scn]) {
    for s in scns {
        let mode = match s.duration { Some(d) => format!("{d}초 동안"), None => format!("총 {}건", s.count) };
        say!("시작: [{}] {} / {mode} / 동시 {} / 속도제한 {:?}", s.name, s.url, s.workers(), s.rate);
    }
}

/// 모든 시나리오의 작업자를 같은 순간에 출발시킨다 (출력 없음)
pub fn begin(scns: &[Scn]) -> Running<'_> {
    let barrier = Arc::new(Barrier::new(scns.iter().map(|s| s.workers()).sum()));
    let wall0 = Local::now();
    let start = Instant::now();
    let progress: Vec<_> = scns.iter().map(|_| Arc::new(Progress::default())).collect();
    let handles = scns.iter().zip(&progress).map(|(s, p)| runner::launch(s, &barrier, start, p.clone())).collect();
    Running { scns, handles, progress, wall0, start }
}

/// 끝나기를 기다려 결과를 출력하고 종료 코드(실패가 있으면 1)를 돌려준다.
pub async fn finish(a: &Args, run: Running<'_>) -> i32 {
    let multi = run.scns.len() > 1;
    let (mut calls, mut fail) = (0, 0);
    let mut reports = vec![];
    for (s, tasks) in run.scns.iter().zip(run.handles) {
        let mut recs = Vec::with_capacity(if s.duration.is_none() { s.count } else { 0 });
        for t in tasks { recs.extend(t.await.unwrap()); }
        if multi { say!("\n=== [{}] {} ===", s.name, s.url); }
        let rep = report::summarize(s, recs, multi, run.wall0, multi && !a.no_log);
        calls += rep.n;
        fail += rep.fail;
        if rep.n > 0 { reports.push(rep); }
    }
    if multi && calls > 0 {
        say!("\n=== 전체 합계 ({}개 시나리오) ===\n{calls}번 호출 중 {}번 성공 ({:.1}%), {fail}번 실패",
             run.scns.len(), calls - fail, (calls - fail) as f64 * 100.0 / calls as f64);
    }
    let combined = (multi && !a.no_log && !reports.is_empty())
        .then(|| report::write_combined(&reports, a.log.as_deref(), run.wall0, calls, fail));
    if a.json { report::print_json(&reports, calls, fail, combined.as_deref()); }
    (fail > 0) as i32
}
