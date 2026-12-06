//! 요청 실행: 작업자(계산대)들이 큐에서 요청을 꺼내 보내고 결과(Rec)를 모은다.
use crate::{config::{try_split_header, Scn}, spool::{Saved, Spool}, util::die};
use reqwest::{header::{HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, CONTENT_ENCODING}, Client, Method, Url};
use std::{collections::BTreeMap, io::Write, net::SocketAddr, sync::{atomic::{AtomicUsize, Ordering}, Arc}, time::{Duration, Instant}};
use tokio::{sync::{Barrier, Mutex}, task::JoinHandle, time::{interval, Interval, MissedTickBehavior}};

// 메모리 절약: 응답 바디는 통째로 담지 않고 스트리밍하면서 필요한 것만 남긴다.
/// 바디 앞부분 보관 한도(바이트)
const HEAD_BYTES: usize = 16 * 1024;
/// 로그에 남기는 바디 글자 수: 성공 응답은 짧게, 실패 응답은 길게
const OK_BODY_CHARS: usize = 256;
const FAIL_BODY_CHARS: usize = 4096;

pub enum Out {
    Resp {
        status: u16,
        version: &'static str,
        remote: Option<SocketAddr>,
        headers: Box<str>, // "이름:값" 한 줄씩. --no-log 면 비어 있음
        raw_len: usize,    // 네트워크로 받은 바이트(압축 해제 전)
        body_len: usize,   // 압축 해제 후 바이트
        contains_ok: Option<bool>,
        body: Box<str>, // 앞부분만 보관
        truncated: bool,
        full: Option<Saved>,         // -v: 바디 전체 (디스크 임시 저장소에 있음)
        final_url: Option<Box<str>>, // -v: 리다이렉트를 따라간 뒤의 최종 URL (같으면 None)
    },
    Err { status: Option<u16>, kind: &'static str, msg: String },
}

/// 상태코드가 성공인지: -e 가 없으면 2xx, 있으면 그 코드만
pub fn status_ok(expect: Option<u16>, status: u16) -> bool {
    expect.map_or((200..300).contains(&status), |e| e == status)
}

impl Out {
    pub fn ok(&self, expect: Option<u16>) -> bool {
        match self {
            Out::Resp { status, contains_ok, .. } => status_ok(expect, *status) && *contains_ok != Some(false),
            Out::Err { .. } => false,
        }
    }
}

/// 실행 중 실시간 집계 (TUI 진행 화면용)
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub fail: AtomicUsize,
}

pub struct Rec {
    pub seq: usize,
    pub worker: usize,
    pub at: Duration,           // 시작 후 요청 발사 시점
    pub ttfb: Option<Duration>, // 응답 헤더를 받기까지
    pub lat: Duration,          // 바디까지 다 받는 데 걸린 시간 (큐 대기 제외)
    pub out: Out,
}

fn err_out(status: Option<u16>, e: &reqwest::Error) -> Out {
    let kind = if e.is_timeout() { "timeout" } else if e.is_connect() { "connect" } else if e.is_body() { "body" }
        else if e.is_decode() { "decode" } else if e.is_redirect() { "redirect" } else if e.is_request() { "request" } else { "other" };
    let (mut msg, mut src) = (e.to_string(), std::error::Error::source(e));
    while let Some(s) = src { msg += &format!(": {s}"); src = s.source(); }
    Out::Err { status, kind, msg }
}

/// 압축 해제된 바디를 받는 쪽: 크기를 세고, 앞부분만 보관하고, -c 문자열을 청크 경계까지 찾는다.
#[derive(Default)]
struct Sink {
    head: Vec<u8>,
    head_limit: usize, // 앞부분 보관 한도(바이트). -v 용 샘플은 무제한
    total: usize,
    needle: Vec<u8>, // 비어 있으면 검사 안 함
    found: bool,
    tail: Vec<u8>, // 청크 경계에 걸친 매치를 위한 직전 바이트
}

impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.total += b.len();
        let room = self.head_limit.saturating_sub(self.head.len());
        self.head.extend_from_slice(&b[..room.min(b.len())]);
        if !self.needle.is_empty() && !self.found {
            self.tail.extend_from_slice(b);
            if memchr::memmem::find(&self.tail, &self.needle).is_some() {
                self.found = true;
                self.tail = Vec::new();
            } else {
                let keep = self.needle.len() - 1;
                let drop = self.tail.len().saturating_sub(keep);
                self.tail.drain(..drop);
            }
        }
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

enum Dec {
    Plain(Sink),
    Gzip(flate2::write::GzDecoder<Sink>),
    Zlib(flate2::write::ZlibDecoder<Sink>),
}

/// 응답 바디를 청크 단위로 받아 (필요하면 gzip/deflate 를 풀어) Sink 에 흘려 넣는다. 메모리는 바디 크기와 무관.
struct BodyReader {
    dec: Dec,
    failed: bool, // 압축이 깨졌으면 그 뒤는 버린다
}

impl BodyReader {
    fn new(enc: &str, needle: Option<&str>, head_limit: usize) -> Self {
        let found = needle.is_none_or(str::is_empty);
        let sink = Sink { head_limit, needle: needle.unwrap_or("").as_bytes().to_vec(), found, ..Default::default() };
        let dec = match enc {
            "gzip" | "x-gzip" => Dec::Gzip(flate2::write::GzDecoder::new(sink)),
            "deflate" => Dec::Zlib(flate2::write::ZlibDecoder::new(sink)),
            _ => Dec::Plain(sink),
        };
        BodyReader { dec, failed: false }
    }

    fn feed(&mut self, chunk: &[u8]) {
        if self.failed { return; }
        let r = match &mut self.dec {
            Dec::Plain(s) => s.write_all(chunk),
            Dec::Gzip(d) => d.write_all(chunk),
            Dec::Zlib(d) => d.write_all(chunk),
        };
        self.failed = r.is_err();
    }

    fn finish(mut self) -> Sink {
        match &mut self.dec {
            Dec::Plain(s) => std::mem::take(s),
            Dec::Gzip(d) => { let _ = d.try_finish(); std::mem::take(d.get_mut()) }
            Dec::Zlib(d) => { let _ = d.try_finish(); std::mem::take(d.get_mut()) }
        }
    }
}

fn version_str(v: reqwest::Version) -> &'static str {
    match v {
        reqwest::Version::HTTP_09 => "HTTP/0.9",
        reqwest::Version::HTTP_10 => "HTTP/1.0",
        reqwest::Version::HTTP_11 => "HTTP/1.1",
        reqwest::Version::HTTP_2 => "HTTP/2.0",
        reqwest::Version::HTTP_3 => "HTTP/3.0",
        _ => "unknown",
    }
}

fn build_headers(s: &Scn) -> Result<HeaderMap, String> {
    let mut hm = HeaderMap::new();
    for h in &s.headers {
        let (k, v) = try_split_header(h)?;
        hm.insert(
            HeaderName::from_bytes(k.as_bytes()).map_err(|e| format!("잘못된 헤더 이름 {k:?}: {e}"))?,
            HeaderValue::from_str(v).map_err(|e| format!("잘못된 헤더 값 {v:?}: {e}"))?,
        );
    }
    if s.compressed && !hm.contains_key(ACCEPT_ENCODING) {
        hm.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip, deflate"));
    }
    Ok(hm)
}

fn parse_method(s: &Scn) -> Result<Method, String> {
    s.method.to_uppercase().parse().map_err(|_| format!("잘못된 메서드: {}", s.method))
}

fn parse_url(s: &Scn) -> Result<Url, String> {
    s.url.parse().map_err(|e| format!("[{}] 잘못된 URL {:?}: {e}", s.name, s.url))
}

/// 실제로 보내지는 요청 헤더(설정한 것 + User-Agent + 압축 요청 시 Accept-Encoding). -v 의 run 기록용
pub fn effective_headers(s: &Scn) -> BTreeMap<String, String> {
    let mut m: BTreeMap<String, String> = build_headers(s).unwrap_or_default().iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("<binary>").to_string())).collect();
    if let Some(ua) = &s.user_agent { m.insert("user-agent".into(), ua.clone()); }
    m
}

/// 요청을 보내지 않고 헤더·메서드·URL 형식만 검증
pub fn check(s: &Scn) -> Result<(), String> {
    build_headers(s)?;
    parse_method(s)?;
    parse_url(s)?;
    Ok(())
}

/// check 를 CLI 용으로: 실패하면 에러를 찍고 종료 코드 2
pub fn validate(s: &Scn) {
    check(s).unwrap_or_else(|e| die(e));
}

/// 한 시나리오의 모든 작업자가 공유하는 상태
struct Job {
    client: Client,
    method: Method,
    url: Url,
    data: Option<String>,
    contains: Option<String>,
    keep_headers: bool,
    spool: Option<Arc<Spool>>, // -v 일 때만
    expect: Option<u16>,
    progress: Arc<Progress>,
    count: usize,
    deadline: Option<Instant>,
    start: Instant,
    next: AtomicUsize,
    limiter: Option<Mutex<Interval>>,
}

impl Job {
    /// 작업자 하나: 끝나는 대로 다음 요청을 꺼내 보낸다 (배치가 아님)
    async fn worker(self: Arc<Self>, id: usize, per_worker: usize, barrier: Arc<Barrier>) -> Vec<Rec> {
        barrier.wait().await;
        let mut recs = Vec::with_capacity(per_worker);
        loop {
            if self.deadline.is_some_and(|d| Instant::now() >= d) { break; }
            let seq = self.next.fetch_add(1, Ordering::Relaxed);
            if self.deadline.is_none() && seq >= self.count { break; }
            if let Some(l) = &self.limiter { l.lock().await.tick().await; }
            let at = self.start.elapsed();
            let t = Instant::now();
            let (ttfb, out) = self.fire(t).await;
            self.progress.done.fetch_add(1, Ordering::Relaxed);
            if !out.ok(self.expect) { self.progress.fail.fetch_add(1, Ordering::Relaxed); }
            recs.push(Rec { seq, worker: id, at, ttfb, lat: t.elapsed(), out });
        }
        recs
    }

    async fn fire(&self, t: Instant) -> (Option<Duration>, Out) {
        let mut r = self.client.request(self.method.clone(), self.url.clone());
        if let Some(d) = &self.data { r = r.body(d.clone()); }
        let mut resp = match r.send().await {
            Ok(resp) => resp,
            Err(e) => return (None, err_out(None, &e)),
        };
        let ttfb = Some(t.elapsed());
        let status = resp.status().as_u16();
        let enc = resp.headers().get(CONTENT_ENCODING).and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        let mut headers = String::new();
        if self.keep_headers {
            for (k, v) in resp.headers() {
                headers.push_str(&format!("{}:{}\n", k.as_str(), v.to_str().unwrap_or("<binary>")));
            }
        }
        // -v 면 바디를 통째로 받아 두었다가 끝나면 디스크 저장소로 보내고 메모리에서는 버린다
        let mut reader = BodyReader::new(&enc, self.contains.as_deref(), if self.spool.is_some() { usize::MAX } else { HEAD_BYTES });
        let mut raw_len = 0;
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => { raw_len += c.len(); reader.feed(&c); }
                Ok(None) => break,
                Err(e) => return (ttfb, err_out(Some(status), &e)),
            }
        }
        let sink = reader.finish();
        let contains_ok = self.contains.as_ref().map(|_| sink.found);
        let ok = status_ok(self.expect, status) && contains_ok != Some(false);
        let limit = if ok { OK_BODY_CHARS } else { FAIL_BODY_CHARS };
        let full = self.spool.as_ref().and_then(|sp| sp.save(&sink.head));
        let final_url = (self.spool.is_some() && resp.url() != &self.url).then(|| resp.url().as_str().into());
        let body: Box<str> = String::from_utf8_lossy(&sink.head).chars().take(limit).collect::<String>().into();
        let out = Out::Resp {
            status, version: version_str(resp.version()), remote: resp.remote_addr(), headers: headers.into(),
            raw_len, body_len: sink.total, contains_ok, truncated: sink.total > body.len(), body, full, final_url,
        };
        (ttfb, out)
    }
}

/// 작업자를 띄운다. 공유 barrier로 모든 시나리오의 작업자가 같은 순간에 출발한다.
pub fn launch(s: &Scn, barrier: &Arc<Barrier>, start: Instant, progress: Arc<Progress>) -> Vec<JoinHandle<Vec<Rec>>> {
    let workers = s.workers();
    let mut cb = Client::builder();
    if let Some(ua) = &s.user_agent { cb = cb.user_agent(ua); }
    let client = cb
        .default_headers(build_headers(s).unwrap_or_else(|e| die(e)))
        .danger_accept_invalid_certs(s.insecure)
        .timeout(Duration::from_secs(s.timeout))
        .pool_max_idle_per_host(workers)
        .build()
        .unwrap();
    let job = Arc::new(Job {
        client,
        method: parse_method(s).unwrap_or_else(|e| die(e)),
        url: parse_url(s).unwrap_or_else(|e| die(e)),
        data: s.data.clone(),
        contains: s.contains.clone(),
        keep_headers: !s.no_log,
        spool: s.verbose.then(|| Spool::create().unwrap_or_else(|e| die(format!("임시 파일 생성 실패: {e}")))),
        expect: s.expect,
        progress,
        count: s.count,
        deadline: s.duration.map(|d| start + Duration::from_secs(d)),
        start,
        next: AtomicUsize::new(0),
        limiter: s.rate.map(|r| {
            let mut i = interval(Duration::from_secs_f64(1.0 / r));
            i.set_missed_tick_behavior(MissedTickBehavior::Delay);
            Mutex::new(i)
        }),
    });
    // 작업자별 결과 Vec 를 미리 잡아 두어 재할당(일시적 2배 메모리)을 피한다
    let per_worker = if s.duration.is_some() { 0 } else { s.count.div_ceil(workers).min(1 << 16) };
    (0..workers).map(|id| tokio::spawn(job.clone().worker(id, per_worker, barrier.clone()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_scn;
    use std::io::{Read, Write};

    #[test]
    fn body_reader_streams_gzip_and_finds_needle_across_chunks() {
        let text = format!("{}NEEDLE{}", "a".repeat(30_000), "b".repeat(30_000));
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(text.as_bytes()).unwrap();
        let gz = e.finish().unwrap();
        let mut r = BodyReader::new("gzip", Some("NEEDLE"), HEAD_BYTES);
        for c in gz.chunks(700) { r.feed(c); } // 작은 청크로 흘려 넣는다
        let s = r.finish();
        assert_eq!(s.total, text.len()); // 풀린 전체 크기를 정확히 센다
        assert!(s.found);
        assert_eq!(s.head.len(), HEAD_BYTES); // 앞부분만 보관
    }

    #[test]
    fn body_reader_plain_boundary_missing_and_corrupt() {
        let mut r = BodyReader::new("", Some("NEEDLE"), HEAD_BYTES);
        for c in b"xxNEEDLExx".chunks(5) { r.feed(c); } // "NEE" | "DLE" 경계에 걸침
        assert!(r.finish().found);
        let mut r = BodyReader::new("", Some("NEEDLE"), HEAD_BYTES);
        for c in b"xxNEEDLxx".chunks(3) { r.feed(c); }
        assert!(!r.finish().found);
        let mut r = BodyReader::new("gzip", None, HEAD_BYTES); // 깨진 gzip 도 패닉 없이 끝난다
        r.feed(b"not gzip");
        assert_eq!(r.finish().total, 0);
        let mut r = BodyReader::new("", Some(""), HEAD_BYTES); // 빈 문자열은 항상 포함
        r.feed("안녕".as_bytes());
        let s = r.finish();
        assert!(s.found && s.total == 6 && String::from_utf8_lossy(&s.head) == "안녕");
    }

    /// 고정 응답을 주는 로컬 서버를 띄우고 포트를 돌려준다
    fn spawn_server(body: &'static str) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf);
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                });
            }
        });
        port
    }

    async fn run_all(s: &Scn) -> Vec<Rec> {
        let barrier = Arc::new(Barrier::new(s.workers()));
        let mut recs = vec![];
        for t in launch(s, &barrier, Instant::now(), Arc::new(Progress::default())) { recs.extend(t.await.unwrap()); }
        recs
    }

    /// 큐 방식으로 5건을 보내고 전부 200 인지, 번호가 중복·누락 없이 한 번씩인지 확인
    #[tokio::test(flavor = "multi_thread")]
    async fn launch_end_to_end() {
        let port = spawn_server("ok");
        let s = test_scn(&[&format!("http://127.0.0.1:{port}/"), "-n", "5", "-w", "2", "--no-log"]);
        let recs = run_all(&s).await;
        assert_eq!(recs.len(), 5);
        assert!(recs.iter().all(|r| matches!(&r.out, Out::Resp { status: 200, body, .. } if &**body == "ok")));
        let mut seqs: Vec<_> = recs.iter().map(|r| r.seq).collect();
        seqs.sort();
        assert_eq!(seqs, [0, 1, 2, 3, 4]);
    }

    /// -v 이면 모든 응답의 바디 전체가 저장소에 남고, 아니면 앞부분만 남는다
    #[tokio::test(flavor = "multi_thread")]
    async fn verbose_keeps_every_full_body() {
        let big: &'static str = Box::leak("x".repeat(20_000).into_boxed_str()); // HEAD_BYTES 보다 큼
        let port = spawn_server(big);
        let url = format!("http://127.0.0.1:{port}/");
        let recs = run_all(&test_scn(&[&url, "-n", "6", "-w", "3", "--no-log", "-v"])).await;
        assert_eq!(recs.len(), 6);
        for r in &recs {
            let Out::Resp { full: Some(f), .. } = &r.out else { panic!("-v 인데 전체 바디가 없음") };
            assert_eq!(f.read().unwrap(), big.as_bytes()); // 6건 모두 잘림 없음
        }
        let recs = run_all(&test_scn(&[&url, "-n", "3", "--no-log"])).await; // -v 없음
        assert!(recs.iter().all(|r| matches!(&r.out, Out::Resp { full: None, truncated: true, body, .. } if body.len() == OK_BODY_CHARS)));
    }
}
