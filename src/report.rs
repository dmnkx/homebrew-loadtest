//! 결과 집계: 화면 요약, jsonl/tsv 로그, 통합 로그, --json 출력.
use crate::{config::Scn, logfile::{log_path, stamp, tsv_path, LogWriter}, runner::{self, status_ok, Out, Rec}};
use chrono::{DateTime, Local, SecondsFormat};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub struct Report<'a> {
    scn: &'a Scn,
    pub n: usize,
    pub fail: usize,
    run: Value,
    summary: Value,
    recs: Vec<Rec>, // 발사 시각 순. 통합 로그가 필요할 때만 보관한다
    log: Option<String>,
    tsv: Option<String>,
}

// ---------- 성공/실패 판정 ----------

struct Verdict {
    status: Option<u16>,
    kind: Option<&'static str>, // status_mismatch | body_mismatch | error
    reason: Option<String>,     // None 이면 성공
}

fn snip(b: &str) -> String {
    b.chars().take(100).collect::<String>().replace('\n', " ")
}

fn judge(s: &Scn, out: &Out) -> Verdict {
    match out {
        Out::Resp { status, contains_ok, body, .. } => {
            let (kind, reason) = if !status_ok(s.expect, *status) {
                let want = s.expect.map_or("2xx".to_string(), |e| e.to_string());
                (Some("status_mismatch"), Some(format!("상태코드 {status} (기대 {want}) / 응답: {}", snip(body))))
            } else if *contains_ok == Some(false) {
                (Some("body_mismatch"), Some(format!("바디에 {:?} 없음 / 응답: {}", s.contains.as_deref().unwrap_or(""), snip(body))))
            } else {
                (None, None)
            };
            Verdict { status: Some(*status), kind, reason }
        }
        Out::Err { status, kind, msg } => Verdict {
            status: *status,
            kind: Some("error"),
            reason: Some(format!("요청 에러({kind}): {msg}")),
        },
    }
}

// ---------- 요청별 기록 (필요할 때 한 건씩 만들어 바로 쓰고 버린다) ----------

/// "이름:값" 줄들 → 이름별 맵 (같은 이름은 ", " 로 이어 붙임)
fn header_map(blob: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::<String, String>::new();
    for (k, v) in blob.lines().filter_map(|l| l.split_once(':')) {
        m.entry(k.to_string()).and_modify(|e| { e.push_str(", "); e.push_str(v); }).or_insert_with(|| v.to_string());
    }
    m
}

/// 긴 값(헤더, 바디)은 줄 맨 뒤로 가도록 별도로 만든다
fn detail(out: &Out) -> Value {
    match out {
        Out::Resp { version, remote, headers, raw_len, body_len, contains_ok, body, truncated, full, final_url, .. } => {
            // -v 면 저장소에서 전체 바디를 읽어 온다
            let (body, truncated) = match full.as_ref().and_then(|f| f.read()) {
                Some(b) => (String::from_utf8_lossy(&b).into_owned(), false),
                None => (body.to_string(), *truncated),
            };
            json!({
                "http_version": version, "remote_addr": remote.map(|a| a.to_string()), "final_url": final_url,
                "raw_bytes": raw_len, "body_bytes": body_len, "contains_ok": contains_ok, "body_truncated": truncated,
                "response_headers": header_map(headers), "body": body,
            })
        }
        Out::Err { kind, msg, .. } => json!({ "error_kind": kind, "error_detail": msg }),
    }
}

fn ts_fn(wall0: DateTime<Local>) -> impl Fn(Duration) -> String {
    move |d| (wall0 + chrono::Duration::from_std(d).unwrap()).to_rfc3339_opts(SecondsFormat::Micros, false)
}

/// 시각과 결과가 앞쪽에 오도록 순서를 정한다 (serde_json preserve_order 로 입력 순서 유지)
fn req_record(s: &Scn, r: &Rec, ts: &dyn Fn(Duration) -> String) -> Value {
    let v = judge(s, &r.out);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mut rec = json!({
        "sent_at": ts(r.at), "scenario": s.name, "seq": r.seq, "status": v.status, "ok": v.reason.is_none(),
        "latency_ms": ms(r.lat), "ttfb_ms": r.ttfb.map(ms),
        "responded_at": r.ttfb.map(|d| ts(r.at + d)), "done_at": ts(r.at + r.lat),
        "fail_kind": v.kind, "fail_reason": v.reason, "type": "req", "worker": r.worker, "at_ms": ms(r.at),
    });
    if let (Some(o), Value::Object(e)) = (rec.as_object_mut(), detail(&r.out)) { o.extend(e); }
    rec
}

fn run_record(s: &Scn, wall0: DateTime<Local>) -> Value {
    let mut run = json!({
        "type": "run", "tool_version": env!("CARGO_PKG_VERSION"), "scenario": s.name,
        "started_at": wall0.to_rfc3339_opts(SecondsFormat::Millis, false),
        "url": s.url, "method": s.method, "headers": s.headers, "user_agent": s.user_agent, "compressed": s.compressed,
        "data": s.data.as_ref().map(|d| d.chars().take(500).collect::<String>()),
        "count": s.count, "concurrency": s.concurrency, "workers": s.workers(), "duration_s": s.duration, "rate": s.rate,
        "timeout_s": s.timeout, "insecure": s.insecure, "expect": s.expect, "contains": s.contains, "verbose": s.verbose,
    });
    // -v: 실제로 보내진 요청 헤더(설정 + UA + Accept-Encoding)도 남긴다
    if let (true, Some(o)) = (s.verbose, run.as_object_mut()) { o.insert("effective_request_headers".into(), json!(runner::effective_headers(s))); }
    run
}

// ---------- 집계 ----------

fn percentile(sorted: &[Duration], q: f64) -> Duration {
    sorted[((sorted.len() - 1) as f64 * q) as usize]
}

/// 결과를 집계해 화면에 출력하고, 요청별 기록을 로그 파일에 한 줄씩 흘려 쓴다.
/// keep_recs: 통합 로그에 쓰려고 recs 를 계속 들고 있을지 (아니면 여기서 해제)
pub fn summarize<'a>(s: &'a Scn, mut recs: Vec<Rec>, multi: bool, wall0: DateTime<Local>, keep_recs: bool) -> Report<'a> {
    let n = recs.len();
    let run = run_record(s, wall0);
    if n == 0 {
        say!("보낸 요청이 없습니다");
        return Report { scn: s, n: 0, fail: 0, run, summary: Value::Null, recs, log: None, tsv: None };
    }
    recs.sort_by_key(|r| r.at);
    let total = recs.iter().map(|r| r.at + r.lat).max().unwrap();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let ts = ts_fn(wall0);

    let log = log_path(s, multi, wall0);
    let mut w = log.as_deref().map(LogWriter::create);
    if let Some(w) = &mut w { w.meta(&run); }

    let mut lat = Vec::with_capacity(n);
    let mut codes = BTreeMap::<u16, usize>::new();
    let mut fails = BTreeMap::<String, usize>::new(); // 실패 사유 → 건수
    for r in &recs {
        lat.push(r.lat);
        if let Out::Resp { status, .. } = &r.out { *codes.entry(*status).or_default() += 1; }
        if let Some(w) = &mut w { w.req(&req_record(s, r, &ts)); }
        if let Some(m) = judge(s, &r.out).reason { *fails.entry(m).or_default() += 1; }
    }
    let fail: usize = fails.values().sum();
    let ok = n - fail;
    lat.sort();
    let (p50, p90, p99) = (percentile(&lat, 0.5), percentile(&lat, 0.9), percentile(&lat, 0.99));
    let (min, max) = (lat[0], lat[n - 1]);
    let rps = n as f64 / total.as_secs_f64();

    say!("{n}번 호출 중 {ok}번 성공 ({:.1}%), {fail}번 실패", ok as f64 * 100.0 / n as f64);
    say!("전체 소요 {total:?} ({rps:.0} req/s)");
    say!("상태코드: {codes:?}");
    if !fails.is_empty() {
        say!("실패 내역:");
        for (m, c) in &fails { say!("  x{c}  {m}"); }
    }
    say!("지연  min {min:?}  p50 {p50:?}  p90 {p90:?}  p99 {p99:?}  max {max:?}");

    let summary = json!({
        "type": "summary", "scenario": s.name, "ended_at": ts(total), "calls": n, "ok": ok, "fail": fail,
        "success_rate": ok as f64 / n as f64, "total_ms": ms(total), "rps": rps,
        "status_codes": codes, "failures": fails,
        "latency_ms": { "min": ms(min), "p50": ms(p50), "p90": ms(p90), "p99": ms(p99), "max": ms(max) },
    });
    if let Some(w) = &mut w { w.meta(&summary); }
    if let Some(p) = &log { say!("상세 로그: {p}\n표 로그:   {}", tsv_path(p)); }
    let tsv = log.as_deref().map(tsv_path);
    Report { scn: s, n, fail, run, summary, recs: if keep_recs { recs } else { Vec::new() }, log, tsv }
}

/// 시나리오가 여러 개일 때 전체를 발사 시각 순으로 합친 통합 로그를 쓰고 경로를 돌려준다.
/// 각 시나리오의 recs 는 이미 시각 순이라 병합(merge)만 하며, 기록은 한 건씩 만들어 바로 쓴다.
pub fn write_combined(reports: &[Report], log: Option<&str>, wall0: DateTime<Local>, calls: usize, fail: usize) -> String {
    std::fs::create_dir_all("logs").ok();
    let path = log.map_or_else(|| format!("logs/{}_all.jsonl", stamp(wall0)), |p| format!("{p}.all"));
    let ts = ts_fn(wall0);
    let mut w = LogWriter::create(&path);
    for r in reports { w.meta(&r.run); }
    let mut next = vec![0usize; reports.len()];
    // 시나리오별 다음 요청 중 가장 일찍 발사된 것을 반복해서 꺼낸다
    while let Some((_, i)) = reports.iter().enumerate()
        .filter_map(|(i, r)| r.recs.get(next[i]).map(|rec| (rec.at, i))).min()
    {
        let (r, idx) = (&reports[i], next[i]);
        next[i] += 1;
        w.req(&req_record(r.scn, &r.recs[idx], &ts));
    }
    for r in reports { w.meta(&r.summary); }
    w.meta(&json!({
        "type": "total", "scenarios": reports.iter().map(|r| r.scn.name.clone()).collect::<Vec<_>>(),
        "calls": calls, "ok": calls - fail, "fail": fail, "success_rate": (calls - fail) as f64 / calls as f64,
    }));
    say!("통합 로그: {path}\n통합 표:   {}", tsv_path(&path));
    path
}

/// --json: stdout 에 결과 요약만 JSON 으로 출력
pub fn print_json(reports: &[Report], calls: usize, fail: usize, combined: Option<&str>) {
    let scenarios: Vec<Value> = reports.iter().map(|r| {
        let mut v = r.summary.clone();
        if let Some(o) = v.as_object_mut() {
            o.insert("log".into(), json!(r.log));
            o.insert("tsv".into(), json!(r.tsv));
        }
        v
    }).collect();
    let out = json!({
        "ok": fail == 0, "calls": calls, "success": calls - fail, "fail": fail,
        "success_rate": (calls > 0).then(|| (calls - fail) as f64 / calls as f64),
        "scenarios": scenarios,
        "combined_log": combined, "combined_tsv": combined.map(tsv_path),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_scn;

    fn resp(status: u16, body: &str, contains_ok: Option<bool>) -> Out {
        Out::Resp { status, version: "HTTP/1.1", remote: None, headers: "".into(), raw_len: 0, body_len: body.len(),
                    contains_ok, body: body.into(), truncated: false, full: None, final_url: None }
    }

    #[test]
    fn judge_rules() {
        let s = test_scn(&["http://x"]);
        assert!(judge(&s, &resp(200, "", None)).reason.is_none());
        assert!(judge(&s, &resp(206, "", None)).reason.is_none()); // 2xx 는 성공
        assert_eq!(judge(&s, &resp(429, "slow down", None)).kind, Some("status_mismatch"));
        let s = test_scn(&["http://x", "-e", "200", "-c", "ok"]);
        assert_eq!(judge(&s, &resp(204, "", None)).kind, Some("status_mismatch")); // -e 가 있으면 그 코드만
        assert_eq!(judge(&s, &resp(200, "no", Some(false))).kind, Some("body_mismatch"));
        let e = Out::Err { status: None, kind: "timeout", msg: "m".into() };
        assert_eq!(judge(&s, &e).kind, Some("error"));
    }

    #[test]
    fn header_map_merges_duplicates() {
        let m = header_map("server:nginx\nset-cookie:a=1\nset-cookie:b=2\nx-time:12:30\n");
        assert_eq!((m["server"].as_str(), m["set-cookie"].as_str(), m["x-time"].as_str()), ("nginx", "a=1, b=2", "12:30"));
    }

    #[test]
    fn percentile_edges() {
        let d: Vec<Duration> = (1..=10).map(Duration::from_millis).collect();
        assert_eq!(percentile(&d, 0.0), Duration::from_millis(1));
        assert_eq!(percentile(&d, 1.0), Duration::from_millis(10));
        assert_eq!(percentile(&d[..1], 0.99), Duration::from_millis(1));
    }
}
