//! 시나리오 설정: JSON 파일(Cfg) + CLI(Args) 를 병합해 실행 단위(Scn)를 만든다.
use crate::{cli::Args, util::die};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Write};

/// JSON 시나리오 파일 형식. 키는 CLI 옵션 이름과 같다.
#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Cfg {
    pub url: Option<String>,
    pub count: Option<usize>,
    pub concurrency: Option<usize>,
    pub duration: Option<u64>,
    pub rate: Option<f64>,
    pub log: Option<String>,
    pub insecure: bool,
    pub headers: BTreeMap<String, String>,
    pub method: Option<String>,
    pub user_agent: Option<String>,
    pub compressed: bool,
    pub data: Option<String>,
    pub expect: Option<u16>,
    pub contains: Option<String>,
    pub timeout: Option<u64>,
    #[serde(alias = "show_body")] // 예전 설정 파일 호환
    pub verbose: bool,
}

/// 파일+CLI를 병합한 실행 단위
pub struct Scn {
    pub name: String,
    pub url: String,
    pub count: usize,
    pub concurrency: Option<usize>,
    pub duration: Option<u64>,
    pub rate: Option<f64>,
    pub log: Option<String>,
    pub no_log: bool,
    pub insecure: bool,
    pub headers: Vec<String>, // "Key: Value" 형태, 뒤에 온 것이 우선
    pub method: String,
    pub user_agent: Option<String>,
    pub compressed: bool,
    pub data: Option<String>,
    pub expect: Option<u16>,
    pub contains: Option<String>,
    pub timeout: u64,
    pub verbose: bool,
}

impl Scn {
    /// 작업자 수: 큐 방식이면 concurrency, 아니면 count 전부(= 한 번에 발사)
    pub fn workers(&self) -> usize {
        match (self.concurrency, self.duration) {
            (Some(w), Some(_)) => w,
            (Some(w), None) => w.min(self.count),
            (None, Some(_)) => 10,
            (None, None) => self.count,
        }
    }
}

pub fn try_split_header(h: &str) -> Result<(&str, &str), String> {
    let (k, v) = h.split_once(':').ok_or_else(|| format!("헤더 형식은 'Key: Value': {h}"))?;
    Ok((k.trim(), v.trim()))
}

pub fn split_header(h: &str) -> (&str, &str) {
    try_split_header(h).unwrap_or_else(|e| die(e))
}

/// CLI 값이 있으면 CLI, 없으면 파일 값
pub fn resolve(a: &Args, cfg: Cfg, name: String) -> Scn {
    let mut headers: Vec<String> = cfg.headers.into_iter().map(|(k, v)| format!("{k}: {v}")).collect();
    headers.extend(a.headers.iter().cloned()); // CLI 헤더가 뒤에 와서 같은 키면 덮어씀
    let s = Scn {
        name,
        url: a.url.clone().or(cfg.url).unwrap_or_else(|| die("URL이 필요합니다 (인자 또는 JSON의 url)")),
        count: a.count.or(cfg.count).unwrap_or(100),
        concurrency: a.concurrency.or(cfg.concurrency),
        duration: a.duration.or(cfg.duration),
        rate: a.rate.or(cfg.rate),
        log: a.log.clone().or(cfg.log),
        no_log: a.no_log,
        insecure: a.insecure || cfg.insecure,
        headers,
        method: a.method.clone().or(cfg.method).unwrap_or_else(|| "GET".into()),
        user_agent: a.user_agent.clone().or(cfg.user_agent),
        compressed: a.compressed || cfg.compressed,
        data: a.data.clone().or(cfg.data),
        expect: a.expect.or(cfg.expect),
        contains: a.contains.clone().or(cfg.contains),
        timeout: a.timeout.or(cfg.timeout).unwrap_or(30),
        verbose: a.verbose || cfg.verbose,
    };
    if s.count == 0 || s.concurrency == Some(0) || s.duration == Some(0) || s.rate.is_some_and(|r| !(r > 0.0)) {
        die(format!("[{}] count/concurrency/duration/rate는 0보다 커야 합니다", s.name));
    }
    s
}

pub fn try_load_cfg(path: &str) -> Result<Cfg, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path} 읽기 실패: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path} 파싱 실패: {e}"))
}

/// -f 파일들(없으면 CLI만)을 읽어 시나리오 목록을 만든다. 시나리오 이름은 파일 이름(확장자 제외).
pub fn load(a: &Args) -> Vec<Scn> {
    if a.file.is_empty() {
        return vec![resolve(a, Cfg::default(), "default".into())];
    }
    a.file.iter().map(|p| {
        let cfg = try_load_cfg(p).unwrap_or_else(|e| die(e));
        let name = std::path::Path::new(p).file_stem().map_or(p.clone(), |s| s.to_string_lossy().into_owned());
        resolve(a, cfg, name)
    }).collect()
}

/// 병합 결과를 다시 설정 파일 형식으로 (--save, --dry-run)
pub fn to_cfg(s: &Scn) -> Cfg {
    Cfg {
        url: Some(s.url.clone()), count: Some(s.count), concurrency: s.concurrency, duration: s.duration, rate: s.rate,
        log: s.log.clone(), insecure: s.insecure,
        headers: s.headers.iter().map(|h| { let (k, v) = split_header(h); (k.to_string(), v.to_string()) }).collect(),
        method: Some(s.method.clone()), user_agent: s.user_agent.clone(), compressed: s.compressed, data: s.data.clone(),
        expect: s.expect, contains: s.contains.clone(), timeout: Some(s.timeout), verbose: s.verbose,
    }
}

/// --template 로 만들어 줄 예시
pub fn template() -> Cfg {
    Cfg {
        url: Some("https://example.com/api/health".into()),
        count: Some(100),
        headers: [("Authorization".to_string(), "Bearer TOKEN".to_string())].into(),
        method: Some("GET".into()),
        expect: Some(200),
        contains: Some("ok".into()),
        timeout: Some(30),
        ..Default::default()
    }
}

/// 이미 있는 파일은 덮어쓰지 않는다
pub fn try_write_new(path: &str, cfg: &Cfg) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)
        .map_err(|e| format!("{path} 생성 실패 (이미 있으면 덮어쓰지 않음): {e}"))?;
    writeln!(f, "{}", serde_json::to_string_pretty(cfg).unwrap()).map_err(|e| e.to_string())
}

pub fn write_new(path: &str, cfg: &Cfg) {
    try_write_new(path, cfg).unwrap_or_else(|e| die(e));
    say!("생성됨: {path}");
}

#[cfg(test)]
pub fn test_scn(argv: &[&str]) -> Scn {
    use clap::Parser;
    let a = Args::parse_from(std::iter::once("loadtest").chain(argv.iter().copied()));
    resolve(&a, Cfg::default(), "t".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn workers_by_mode() {
        assert_eq!(test_scn(&["http://x", "-n", "300"]).workers(), 300); // 전부 동시
        assert_eq!(test_scn(&["http://x", "-n", "300", "-w", "100"]).workers(), 100); // 큐
        assert_eq!(test_scn(&["http://x", "-n", "5", "-w", "100"]).workers(), 5); // count보다 크면 count
        assert_eq!(test_scn(&["http://x", "-D", "10"]).workers(), 10); // 지속 모드 기본값
    }

    #[test]
    fn cli_overrides_file_and_headers_merge() {
        let a = Args::parse_from(["loadtest", "-n", "5", "-H", "A: cli", "http://x"]);
        let cfg: Cfg = serde_json::from_str(r#"{"count":10,"concurrency":3,"headers":{"A":"file"}}"#).unwrap();
        let s = resolve(&a, cfg, "t".into());
        assert_eq!((s.count, s.concurrency), (5, Some(3)));
        assert_eq!(s.headers, ["A: file", "A: cli"]); // 뒤(CLI)가 우선
    }

    #[test]
    fn unknown_json_key_is_error() {
        assert!(serde_json::from_str::<Cfg>(r#"{"cuont":1}"#).is_err());
    }
}
