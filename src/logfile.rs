//! 로그 파일 출력: jsonl(상세)과 tsv(표)
use crate::{config::Scn, util::die};
use chrono::{DateTime, Local};
use serde_json::Value;
use std::io::Write;

const TSV_COLS: &[&str] = &[
    "sent_at", "scenario", "seq", "status", "ok", "latency_ms", "ttfb_ms", "responded_at", "done_at", "worker",
    "fail_kind", "error_kind", "remote_addr", "http_version", "raw_bytes", "body_bytes", "server", "content_type",
    "fail_reason", "body_head",
];

fn flat(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

fn tsv_cell(v: &Value, col: &str) -> String {
    let x = match col {
        "server" => &v["response_headers"]["server"],
        "content_type" => &v["response_headers"]["content-type"],
        "body_head" => return v["body"].as_str().map(|b| flat(&b.chars().take(100).collect::<String>())).unwrap_or_default(),
        _ => &v[col],
    };
    match x {
        Value::Null => String::new(),
        Value::String(s) => flat(s),
        Value::Number(n) if n.is_f64() => format!("{:.3}", n.as_f64().unwrap()),
        o => o.to_string(),
    }
}

/// jsonl 경로에서 .tsv 경로를 만든다 (.jsonl 이면 확장자 교체, 아니면 뒤에 .tsv)
pub fn tsv_path(p: &str) -> String {
    format!("{}.tsv", p.strip_suffix(".jsonl").unwrap_or(p))
}

type Out = std::io::BufWriter<std::fs::File>;

fn create(path: &str) -> Out {
    std::io::BufWriter::new(std::fs::File::create(path).unwrap_or_else(|e| die(format!("{path} 생성 실패: {e}"))))
}

/// jsonl(상세)과 tsv(표)를 한 줄씩 흘려 쓴다. 기록을 메모리에 모아 두지 않는다.
pub struct LogWriter {
    jsonl: Out,
    tsv: Out,
}

impl LogWriter {
    pub fn create(path: &str) -> Self {
        let mut tsv = create(&tsv_path(path));
        writeln!(tsv, "{}", TSV_COLS.join("\t")).ok();
        LogWriter { jsonl: create(path), tsv }
    }

    /// run / summary / total 같은 줄: jsonl 에만 쓴다
    pub fn meta(&mut self, v: &Value) {
        writeln!(self.jsonl, "{v}").ok();
    }

    /// 요청 기록: jsonl 과 tsv 양쪽에 쓴다
    pub fn req(&mut self, v: &Value) {
        writeln!(self.jsonl, "{v}").ok();
        writeln!(self.tsv, "{}", TSV_COLS.iter().map(|c| tsv_cell(v, c)).collect::<Vec<_>>().join("\t")).ok();
    }
}

pub fn stamp(wall0: DateTime<Local>) -> String {
    wall0.format("%Y%m%d-%H%M%S").to_string()
}

/// 시나리오의 상세 로그 경로. --no-log 면 None, 경로 지정이 없으면 logs/<시각>_<이름>.jsonl
pub fn log_path(s: &Scn, multi: bool, wall0: DateTime<Local>) -> Option<String> {
    match (&s.log, s.no_log) {
        (Some(p), _) => Some(if multi { format!("{p}.{}", s.name) } else { p.clone() }),
        (None, true) => None,
        (None, false) => {
            std::fs::create_dir_all("logs").ok();
            Some(format!("logs/{}_{}.jsonl", stamp(wall0), s.name))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tsv_helpers() {
        assert_eq!(tsv_path("logs/a.jsonl"), "logs/a.tsv");
        assert_eq!(tsv_path("run.jsonl.all"), "run.jsonl.all.tsv");
        let v = json!({"fail_reason": "a\tb\nc", "latency_ms": 1.23456, "status": null, "response_headers": {"server": "nginx"}});
        assert_eq!(tsv_cell(&v, "fail_reason"), "a b c"); // 줄이 깨지지 않게
        assert_eq!(tsv_cell(&v, "latency_ms"), "1.235");
        assert_eq!(tsv_cell(&v, "status"), "");
        assert_eq!(tsv_cell(&v, "server"), "nginx");
    }

    #[test]
    fn log_path_rules() {
        let now = Local::now();
        assert_eq!(log_path(&crate::config::test_scn(&["http://x", "--no-log"]), false, now), None);
        assert_eq!(log_path(&crate::config::test_scn(&["http://x", "--log", "r.jsonl"]), false, now).as_deref(), Some("r.jsonl"));
        assert_eq!(log_path(&crate::config::test_scn(&["http://x", "--log", "r.jsonl"]), true, now).as_deref(), Some("r.jsonl.t")); // 여러 개면 .이름
    }
}
