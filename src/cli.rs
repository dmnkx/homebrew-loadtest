use clap::Parser;

pub const HELP: &str = "\
인자 없이 실행하면 설정 화면(TUI)이 뜹니다.

예시:
  loadtest https://example.com/ -n 100               100건을 한꺼번에(전부 동시) 호출
  loadtest https://example.com/ -n 300 -w 100        300건을 동시 100개 상한으로 (끝나는 대로 다음 요청, 배치 아님)
  loadtest https://example.com/ -D 60 -w 20 -r 50    60초 동안 동시 20, 초당 50건 제한
  loadtest -f bot.json -f user.json                  시나리오 파일 여러 개를 같은 순간에 동시 실행
  loadtest -f bot.json --dry-run                     요청 없이 병합된 최종 설정만 JSON으로 출력
  loadtest -f bot.json --json                        결과 요약만 stdout에 JSON으로 (사람용 출력은 stderr)
  loadtest --template my.json                        예시 설정 파일 생성

JSON 설정 키 (CLI 옵션 이름과 동일, 모두 선택):
  url, count, concurrency, duration, rate, log, insecure, headers{}, method,
  user_agent, compressed, data, expect, contains, timeout, verbose (예전 이름 show_body 도 인식)
  병합: CLI 옵션 > JSON. headers는 합쳐지고 같은 키는 CLI가 우선. 알 수 없는 키는 오류.

성공 판정: -e 없으면 2xx, 있으면 그 상태코드만 성공. -c 가 있으면 응답 바디에 그 문자열이 있어야 성공.
종료 코드: 0 전부 성공 / 1 실패 있음 / 2 사용법·설정 오류
로그: logs/<시각>_<이름>.jsonl(상세) 과 .tsv(표). -f 가 여러 개면 _all 통합본도 생성. --no-log 로 끔.
      jsonl 앞쪽 필드: sent_at, scenario, seq, status, ok, latency_ms, ttfb_ms, responded_at, done_at, fail_kind
      기본은 응답 바디를 성공 256자/실패 4096자만 남김. -v 를 주면 모든 응답의 바디 전체 + 최종 URL + 실제 요청 헤더를 남김.";

#[derive(Parser)]
#[command(about = "JSON 시나리오(-f)를 여러 개 동시에 실행하는 부하 테스트 도구. CLI 옵션은 모든 시나리오에 공통으로 덮어쓴다", after_help = HELP)]
pub struct Args {
    /// 예시 템플릿 JSON을 해당 경로에 생성하고 종료
    #[arg(long, value_name = "PATH")]
    pub template: Option<String>,
    /// 현재 옵션(파일+CLI 병합 결과)을 JSON으로 저장하고 종료 (-f 하나일 때만)
    #[arg(long, value_name = "PATH")]
    pub save: Option<String>,
    /// 대상 URL (JSON 파일에 있으면 생략 가능)
    pub url: Option<String>,
    /// JSON 시나리오 파일. 여러 번 지정하면 전부 같은 순간에 동시 실행. 헤더는 합쳐지고 나머지는 CLI가 우선
    #[arg(short = 'f', long)]
    pub file: Vec<String>,
    /// 총 요청 수 (기본 100)
    #[arg(short = 'n', long)]
    pub count: Option<usize>,
    /// 동시에 날아가는 요청 수 상한 (큐 방식). 생략하면 count 전부 동시에 발사
    #[arg(short = 'w', long)]
    pub concurrency: Option<usize>,
    /// 지정한 초 동안 계속 호출 (count 무시, concurrency 기본 10)
    #[arg(short = 'D', long)]
    pub duration: Option<u64>,
    /// 초당 요청 수 제한 (시나리오별, 예: 50)
    #[arg(short = 'r', long)]
    pub rate: Option<f64>,
    /// 상세 로그(JSON Lines) 경로. 기본: logs/<시각>_<이름>.jsonl. 시나리오가 여러 개면 뒤에 .이름 이 붙음
    #[arg(long, value_name = "PATH")]
    pub log: Option<String>,
    /// 상세 로그 파일을 만들지 않음
    #[arg(long)]
    pub no_log: bool,
    /// 결과 요약을 stdout에 JSON으로 출력 (사람용 출력은 stderr로)
    #[arg(long)]
    pub json: bool,
    /// 요청을 보내지 않고 병합된 최종 설정을 JSON으로 출력하고 종료
    #[arg(long)]
    pub dry_run: bool,
    /// TLS 인증서 검증 안 함 (자체서명 스테이징용)
    #[arg(short = 'k', long)]
    pub insecure: bool,
    /// 헤더 (반복 가능): -H "Authorization: Bearer x"
    #[arg(short = 'H', long = "header")]
    pub headers: Vec<String>,
    #[arg(short = 'X', long)]
    pub method: Option<String>,
    /// User-Agent 헤더
    #[arg(short = 'A', long)]
    pub user_agent: Option<String>,
    /// Accept-Encoding: gzip, deflate 전송 (응답 압축 해제는 항상 자동)
    #[arg(long)]
    pub compressed: bool,
    /// 요청 바디
    #[arg(short = 'd', long)]
    pub data: Option<String>,
    /// 기대 상태코드 (다르면 실패로 집계, 생략 시 2xx가 성공)
    #[arg(short = 'e', long)]
    pub expect: Option<u16>,
    /// 응답 바디에 반드시 포함되어야 할 문자열
    #[arg(short = 'c', long)]
    pub contains: Option<String>,
    /// 타임아웃(초)
    #[arg(short = 't', long)]
    pub timeout: Option<u64>,
    /// 상세 로그: 모든 응답의 바디 전체, 최종 URL, 실제 요청 헤더까지 로그(jsonl)에 기록 (바디는 임시로 디스크를 씀)
    #[arg(short = 'v', long, alias = "show-body")]
    pub verbose: bool,
}
