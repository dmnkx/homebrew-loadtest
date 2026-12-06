//! 설정 폼: 상태, 키 입력 처리, 폼 <-> 설정 변환. 화면 그리기는 mod.rs
use crate::{cli::Args, config::{self, Cfg, Scn}, runner};
use clap::Parser;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Text, Toggle }

pub struct Field { pub label: &'static str, pub hint: &'static str, pub kind: Kind, pub text: String, pub on: bool }

fn text(label: &'static str, hint: &'static str, default: &str) -> Field {
    Field { label, hint, kind: Kind::Text, text: default.into(), on: false }
}

fn toggle(label: &'static str, hint: &'static str, on: bool) -> Field {
    Field { label, hint, kind: Kind::Toggle, text: String::new(), on }
}

/// 폼의 칸. 순서가 곧 화면 순서이고, 칸의 정의(라벨·힌트·기본값)는 field() 한 곳에만 있다.
#[derive(Clone, Copy)]
pub enum Id { File, Url, Count, Conc, Dur, Rate, Method, Ua, Headers, Data, Expect, Contains, Timeout, Compressed, Insecure, Log, Verbose }

impl Id {
    const ALL: [Id; 17] = [
        Id::File, Id::Url, Id::Count, Id::Conc, Id::Dur, Id::Rate, Id::Method, Id::Ua,
        Id::Headers, Id::Data, Id::Expect, Id::Contains, Id::Timeout, Id::Compressed, Id::Insecure, Id::Log, Id::Verbose,
    ];

    fn field(self) -> Field {
        match self {
            Id::File => text("설정 파일(JSON)", "경로 입력 후 Enter=불러오기, Ctrl+S=현재 값 저장", ""),
            Id::Url => text("URL", "필수", ""),
            Id::Count => text("총 요청 수", "기본 100", "100"),
            Id::Conc => text("동시 수(-w)", "비우면 전부 동시에 발사", ""),
            Id::Dur => text("지속 시간(초)", "채우면 총 요청 수 대신 이 시간 동안 계속", ""),
            Id::Rate => text("초당 제한(-r)", "예: 0.8, 50", ""),
            Id::Method => text("메서드", "GET, POST …", "GET"),
            Id::Ua => text("User-Agent", "", ""),
            Id::Headers => text("헤더", "Key: Value | Key: Value", ""),
            Id::Data => text("바디(-d)", "", ""),
            Id::Expect => text("기대 상태코드", "비우면 2xx 가 성공", ""),
            Id::Contains => text("바디 포함 문자열", "응답에 이 문자열이 있어야 성공", ""),
            Id::Timeout => text("타임아웃(초)", "기본 30", "30"),
            Id::Compressed => toggle("압축 요청", "Space: Accept-Encoding gzip", false),
            Id::Insecure => toggle("인증서 검증 끔", "Space: 자체서명 스테이징용", false),
            Id::Log => toggle("로그 파일 생성", "Space: logs/ 에 jsonl, tsv", true),
            Id::Verbose => toggle("상세 로그(-v)", "Space: 모든 응답 바디 전체 + 최종 URL + 요청 헤더를 로그에 (디스크 사용)", false),
        }
    }
}

pub enum Action { Quit, Run(Scn) }

pub struct Form {
    pub fields: Vec<Field>,
    pub sel: usize, // fields.len() 이면 [실행] 줄
    pub msg: String,
}

impl Form {
    pub fn new() -> Self {
        Form { fields: Id::ALL.iter().map(|id| id.field()).collect(), sel: Id::Url as usize, msg: String::new() }
    }

    pub fn rows(&self) -> usize {
        self.fields.len() + 1 // 마지막 줄은 [실행]
    }

    fn step(&mut self, d: isize) {
        self.sel = (self.sel as isize + d).rem_euclid(self.rows() as isize) as usize;
    }

    fn get(&self, id: Id) -> &str {
        self.fields[id as usize].text.trim()
    }

    fn set(&mut self, id: Id, v: Option<String>) {
        self.fields[id as usize].text = v.unwrap_or_default();
    }

    fn is_on(&self, id: Id) -> bool {
        self.fields[id as usize].on
    }

    fn opt_str(&self, id: Id) -> Option<String> {
        Some(self.get(id)).filter(|t| !t.is_empty()).map(String::from)
    }

    fn opt_num<T: std::str::FromStr>(&self, id: Id) -> Result<Option<T>, String> {
        match self.get(id) {
            "" => Ok(None),
            t => t.parse().map(Some).map_err(|_| format!("{}: 올바른 숫자가 아닙니다 ({t})", self.fields[id as usize].label)),
        }
    }

    /// 폼 → 설정. 형식이 틀리면 화면에 보여줄 메시지를 돌려준다.
    pub fn to_cfg(&self) -> Result<Cfg, String> {
        let url = self.opt_str(Id::Url).ok_or("URL을 입력하세요")?;
        let (count, concurrency) = (self.opt_num::<usize>(Id::Count)?, self.opt_num::<usize>(Id::Conc)?);
        let (duration, rate) = (self.opt_num::<u64>(Id::Dur)?, self.opt_num::<f64>(Id::Rate)?);
        if count == Some(0) || concurrency == Some(0) || duration == Some(0) || rate.is_some_and(|r| !(r > 0.0)) {
            return Err("총 요청 수/동시 수/지속 시간/초당 제한은 0보다 커야 합니다".into());
        }
        let mut headers = BTreeMap::new();
        for part in self.get(Id::Headers).split('|').map(str::trim).filter(|p| !p.is_empty()) {
            let (k, v) = config::try_split_header(part)?;
            headers.insert(k.to_string(), v.to_string());
        }
        Ok(Cfg {
            url: Some(url), count, concurrency, duration, rate, headers,
            method: self.opt_str(Id::Method), user_agent: self.opt_str(Id::Ua), data: self.opt_str(Id::Data),
            expect: self.opt_num(Id::Expect)?, contains: self.opt_str(Id::Contains), timeout: self.opt_num(Id::Timeout)?,
            compressed: self.is_on(Id::Compressed), insecure: self.is_on(Id::Insecure), verbose: self.is_on(Id::Verbose),
            ..Default::default()
        })
    }

    /// 폼 → 실행 단위 (헤더·메서드·URL 형식까지 검증)
    pub fn build_scn(&self) -> Result<Scn, String> {
        let cfg = self.to_cfg()?;
        let a = Args::parse_from(if self.is_on(Id::Log) { vec!["loadtest"] } else { vec!["loadtest", "--no-log"] });
        let s = config::resolve(&a, cfg, "tui".into());
        runner::check(&s)?;
        Ok(s)
    }

    /// 설정 → 폼 (JSON 불러오기)
    fn fill(&mut self, c: Cfg) {
        self.set(Id::Url, c.url);
        self.set(Id::Count, c.count.map(|v| v.to_string()).or(Some("100".into())));
        self.set(Id::Conc, c.concurrency.map(|v| v.to_string()));
        self.set(Id::Dur, c.duration.map(|v| v.to_string()));
        self.set(Id::Rate, c.rate.map(|v| v.to_string()));
        self.set(Id::Method, c.method.or(Some("GET".into())));
        self.set(Id::Ua, c.user_agent);
        self.set(Id::Headers, Some(c.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(" | ")));
        self.set(Id::Data, c.data);
        self.set(Id::Expect, c.expect.map(|v| v.to_string()));
        self.set(Id::Contains, c.contains);
        self.set(Id::Timeout, c.timeout.map(|v| v.to_string()).or(Some("30".into())));
        self.fields[Id::Compressed as usize].on = c.compressed;
        self.fields[Id::Insecure as usize].on = c.insecure;
        self.fields[Id::Verbose as usize].on = c.verbose;
    }

    fn load_file(&mut self) {
        let path = self.get(Id::File).to_string();
        self.msg = match config::try_load_cfg(&path) {
            Ok(c) => { self.fill(c); format!("불러옴: {path}") }
            Err(e) => e,
        };
    }

    fn save_file(&mut self) {
        let path = self.get(Id::File).to_string();
        self.msg = if path.is_empty() {
            "저장할 경로를 '설정 파일' 칸에 입력하세요".into()
        } else {
            match self.to_cfg().and_then(|c| config::try_write_new(&path, &c)) {
                Ok(()) => format!("저장됨: {path}"),
                Err(e) => e,
            }
        };
    }

    fn try_run(&mut self) -> Option<Action> {
        match self.build_scn() {
            Ok(s) => Some(Action::Run(s)),
            Err(e) => { self.msg = e; None }
        }
    }

    /// 키 하나를 처리한다. 종료/실행이 결정되면 Action 을 돌려준다.
    pub fn on_key(&mut self, k: KeyEvent) -> Option<Action> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        self.msg.clear();
        let on_run = self.sel == self.fields.len();
        let kind = self.fields.get(self.sel).map(|f| f.kind);
        match (k.code, ctrl) {
            (KeyCode::Char('c'), true) | (KeyCode::Esc, _) => return Some(Action::Quit),
            (KeyCode::Char('r'), true) => return self.try_run(),
            (KeyCode::Char('s'), true) => self.save_file(),
            (KeyCode::Char('u'), true) if !on_run => self.fields[self.sel].text.clear(),
            (KeyCode::Up | KeyCode::BackTab, _) => self.step(-1),
            (KeyCode::Down | KeyCode::Tab, _) => self.step(1),
            (KeyCode::Enter, _) if on_run => return self.try_run(),
            (KeyCode::Enter, _) if self.sel == Id::File as usize && !self.get(Id::File).is_empty() => self.load_file(),
            (KeyCode::Enter, _) => self.step(1),
            (KeyCode::Backspace, _) if !on_run => { self.fields[self.sel].text.pop(); }
            (KeyCode::Char(' '), false) if kind == Some(Kind::Toggle) => {
                let f = &mut self.fields[self.sel];
                f.on = !f.on;
            }
            (KeyCode::Char(c), false) if kind == Some(Kind::Text) => self.fields[self.sel].text.push(c),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn type_str(f: &mut Form, s: &str) {
        for c in s.chars() { f.on_key(key(KeyCode::Char(c))); }
    }

    #[test]
    fn typing_editing_and_toggle() {
        let mut f = Form::new();
        type_str(&mut f, "abc"); // 처음 선택은 URL 칸
        f.on_key(key(KeyCode::Backspace));
        assert_eq!(f.get(Id::Url), "ab");
        f.sel = Id::Compressed as usize;
        f.on_key(key(KeyCode::Char(' ')));
        assert!(f.is_on(Id::Compressed));
        type_str(&mut f, "zzz"); // 토글 칸에 글자는 무시
        assert_eq!(f.fields[Id::Compressed as usize].text, "");
        f.sel = f.fields.len(); // [실행] 줄에서 글자 입력은 무시
        type_str(&mut f, "x");
        f.on_key(key(KeyCode::Down));
        assert_eq!(f.sel, 0); // 맨 아래에서 아래로 가면 맨 위로
    }

    #[test]
    fn to_cfg_validation() {
        let mut f = Form::new();
        assert!(f.to_cfg().is_err()); // URL 없음
        f.set(Id::Url, Some("http://x".into()));
        assert!(f.to_cfg().is_ok());
        f.set(Id::Count, Some("abc".into()));
        assert!(f.to_cfg().err().unwrap().contains("숫자"));
        f.set(Id::Count, Some("0".into()));
        assert!(f.to_cfg().is_err());
        f.set(Id::Count, Some("5".into()));
        f.set(Id::Headers, Some("A: 1 | B: x;q=0.9".into()));
        let c = f.to_cfg().unwrap();
        assert_eq!((c.count, c.headers["A"].as_str(), c.headers["B"].as_str()), (Some(5), "1", "x;q=0.9"));
        f.set(Id::Headers, Some("oops".into()));
        assert!(f.to_cfg().is_err());
    }

    #[test]
    fn build_scn_checks_url_and_fill_roundtrip() {
        let mut f = Form::new();
        f.set(Id::Url, Some("ht!tp://x".into()));
        assert!(f.build_scn().is_err());
        let cfg: Cfg = serde_json::from_str(r#"{"url":"http://x","count":7,"concurrency":3,"headers":{"A":"1"},"compressed":true}"#).unwrap();
        f.fill(cfg);
        let s = f.build_scn().unwrap();
        assert_eq!((s.count, s.concurrency, s.compressed, s.headers), (7, Some(3), true, vec!["A: 1".to_string()]));
    }

    #[test]
    fn ctrl_r_with_empty_url_shows_message() {
        let mut f = Form::new();
        let a = f.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert!(a.is_none() && f.msg.contains("URL"));
        assert!(matches!(f.on_key(key(KeyCode::Esc)), Some(Action::Quit)));
    }
}
