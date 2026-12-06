# loadtest

지정한 URL을 **한꺼번에 / 일정한 동시 수로 / 일정한 속도로** 호출하고, 응답이 기대대로 오는지 확인하는 Rust 부하 테스트 CLI입니다.
특정 헤더(User-Agent 등)를 붙여서 순간적으로 몰리는 요청(예: 링크 미리보기 크롤러)을 재현하는 데 맞춰 만들었습니다.

- 요청 N개를 전부 동시에 발사하거나, 동시 수 상한을 두고(큐 방식), 지정한 시간 동안 계속, 초당 속도를 제한해서 호출
- JSON 파일로 시나리오를 저장하고, 파일 여러 개를 **같은 순간에 동시에** 실행
- 성공/실패 판정(상태코드, 응답 바디 포함 문자열), 실패 사유별 집계, 지연 시간(p50/p90/p99)
- 요청별 상세 로그(jsonl)와 표 로그(tsv)
- 인자 없이 실행하면 설정 화면(TUI)

## 설치 (Homebrew)

~~~
brew install dmnkx/loadtest/loadtest
~~~

배포: `Cargo.toml`의 `version`을 올려 main에 푸시하면 GitHub Actions가 `scripts/release.sh`로 태그 푸시 + Formula 갱신까지 한다 (version이 그대로면 건너뜀).

## 빌드

~~~
cargo build --release
./target/release/loadtest --help
~~~

Rust(stable)만 있으면 됩니다. 테스트는 `cargo test`입니다.

## 빠른 시작

~~~
# 100건을 한꺼번에(전부 동시) 호출
loadtest https://example.com/ -n 100

# 300건을 동시 100개 상한으로 (끝나는 대로 다음 요청이 나감)
loadtest https://example.com/ -n 300 -w 100

# 60초 동안 동시 20개, 초당 최대 50건
loadtest https://example.com/ -D 60 -w 20 -r 50

# 헤더와 User-Agent 지정, 상태코드와 바디 확인
loadtest https://example.com/ -n 50 -A "MyBot/1.0" -H "Accept-Language: ko" -e 200 -c "<title>"
~~~

인자 없이 `loadtest`만 실행하면 값을 채워서 바로 실행할 수 있는 설정 화면(TUI)이 뜹니다. 진행 상황이 실시간으로 보이고, 끝나면 결과가 터미널에 출력됩니다.

## 동시성 모델

| 옵션 | 동작 |
|---|---|
| (기본) | `-n`개를 **전부 동시에** 발사 (순간 몰림 재현) |
| `-w N` | 계산대 N개. 하나가 끝나는 즉시 다음 요청을 가져감 (N개씩 끊어서 처리하지 않음) |
| `-D 초` | `-n` 대신 지정한 시간 동안 계속 호출 (동시 수 기본 10) |
| `-r 초당건수` | 동시 수와 별개로 초당 요청 수를 제한 (시나리오별) |

## 옵션

| 옵션 | 설명 |
|---|---|
| `-f, --file` | JSON 시나리오 파일. 여러 번 주면 전부 동시에 실행 |
| `-n, --count` | 총 요청 수 (기본 100) |
| `-w, --concurrency` | 동시 수 상한 |
| `-D, --duration` | 지속 시간(초) |
| `-r, --rate` | 초당 요청 수 제한 |
| `-H, --header` | 헤더 (반복 가능) `"Key: Value"` |
| `-X, --method` | 메서드 (기본 GET) |
| `-A, --user-agent` | User-Agent |
| `-d, --data` | 요청 바디 |
| `--compressed` | `Accept-Encoding: gzip, deflate` 전송 (응답 압축 해제는 항상 자동) |
| `-e, --expect` | 기대 상태코드 |
| `-c, --contains` | 응답 바디에 있어야 할 문자열 |
| `-t, --timeout` | 타임아웃(초, 기본 30) |
| `-k, --insecure` | TLS 인증서 검증 안 함 |
| `-v, --verbose` | 상세 로그 (아래 참고) |
| `--log PATH` / `--no-log` | 로그 경로 지정 / 로그 파일 만들지 않음 |
| `--json` | 결과 요약만 stdout에 JSON으로 (사람용 출력은 stderr) |
| `--dry-run` | 요청을 보내지 않고 병합된 최종 설정만 JSON으로 출력 |
| `--template PATH` | 예시 설정 파일 생성 |
| `--save PATH` | 현재 옵션(파일+CLI 병합 결과)을 JSON으로 저장 |

CLI 옵션은 JSON 파일 값보다 우선하고, 헤더는 합쳐집니다(같은 키는 CLI가 우선). `-f`가 여러 개일 때 CLI 옵션은 모든 파일에 공통으로 적용됩니다.

**성공 판정**: `-e`가 없으면 2xx, 있으면 그 상태코드만 성공입니다. `-c`가 있으면 응답 바디(압축을 푼 뒤 전체)에 그 문자열이 있어야 성공입니다.

**종료 코드**: `0` 전부 성공 / `1` 실패 있음 / `2` 사용법·설정 오류

## JSON 설정 파일

`loadtest --template my.json`으로 예시를 만들 수 있습니다. 키는 CLI 옵션 이름과 같고 모두 선택입니다. 알 수 없는 키는 오타 방지를 위해 오류로 처리합니다.

~~~json
{
  "url": "https://example.com/page",
  "count": 300,
  "concurrency": 100,
  "rate": null,
  "method": "GET",
  "user_agent": "MyBot/1.0",
  "compressed": true,
  "headers": { "Range": "bytes=0-524288", "Connection": "close" },
  "expect": null,
  "contains": null,
  "timeout": 30
}
~~~

키: `url, count, concurrency, duration, rate, log, insecure, headers, method, user_agent, compressed, data, expect, contains, timeout, verbose`

여러 시나리오를 동시에 실행하려면 파일을 나눠서 `-f`를 여러 번 줍니다. 예를 들어 봇 트래픽과 일반 사용자 트래픽을 같은 순간에 보낼 수 있습니다.

~~~
loadtest -f bot.json -f user.json
~~~

## 로그

실행하면 `logs/`에 요청별 기록이 남습니다.

| 파일 | 내용 |
|---|---|
| `logs/<시각>_<이름>.jsonl` | 요청마다 한 줄(JSON). 상세본 |
| `logs/<시각>_<이름>.tsv` | 같은 내용의 표 (스프레드시트로 열기 좋음) |
| `logs/<시각>_all.jsonl` / `.tsv` | `-f`가 여러 개일 때, 전체를 발사 시각 순으로 합친 통합본 |

jsonl의 앞쪽 필드: `sent_at, scenario, seq, status, ok, latency_ms, ttfb_ms, responded_at, done_at, fail_kind`
이후 응답 헤더, 바디, 서버 주소 등이 이어집니다. 에러일 때는 에러 종류(timeout/connect 등)와 원인 체인이 남습니다.

- 응답 바디는 기본적으로 성공은 256자, 실패는 4096자까지만 남깁니다 (메모리 절약).
- `-v`를 주면 **모든 응답의 바디 전체**, 리다이렉트 후 최종 URL, 실제로 보내진 요청 헤더까지 남깁니다. 바디는 임시로 디스크에 보관했다가 로그에 쓰므로 디스크를 많이 쓸 수 있습니다.
- 응답 바디는 스트리밍으로 받아서 메모리에는 크기만 세고 앞부분만 보관합니다.

~~~
# 표로 보기
column -t -s $'\t' logs/..._all.tsv | less -S

# 실패만 골라서 (jq)
jq -c 'select(.ok==false) | {sent_at,scenario,status,fail_reason}' logs/*_all.jsonl
~~~

## 사용 시 주의

이 도구는 부하를 발생시킵니다. **트래픽을 보낼 권한이 있는 서버**(본인 소유 또는 허락받은 대상)에만 사용하세요. 대상 서버의 속도 제한이나 보호 설정에 걸려 429/403 등이 나올 수 있고, 이것은 도구의 오류가 아니라 서버가 요청을 막은 결과입니다.

## 라이선스

소스 공개(source-available) 라이선스입니다. **오픈소스 라이선스가 아닙니다.**

- 누구나 상업적 용도를 포함해 자유롭게 사용할 수 있습니다.
- 수정하지 않은 원본은 라이선스 전문과 저작권 표시를 붙여 재배포할 수 있습니다.
- **수정본이나 파생물의 배포는 금지**입니다. 개인/내부 용도의 수정과 원본 저장소로의 풀 리퀘스트 제안은 허용됩니다.

자세한 내용은 [`LICENSE`](LICENSE)를 보세요.
