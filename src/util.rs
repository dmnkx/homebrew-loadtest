use std::sync::atomic::{AtomicBool, Ordering};

static JSON_MODE: AtomicBool = AtomicBool::new(false);

/// --json 모드: 사람용 출력은 stderr로 보내고 stdout에는 JSON 요약만 남긴다
pub fn set_json_mode(on: bool) {
    JSON_MODE.store(on, Ordering::Relaxed);
}

pub fn json_mode() -> bool {
    JSON_MODE.load(Ordering::Relaxed)
}

/// 사람용 출력. --json 모드에서는 stderr, 아니면 stdout
macro_rules! say {
    ($($t:tt)*) => {
        if $crate::util::json_mode() { eprintln!($($t)*) } else { println!($($t)*) }
    };
}

/// 사용법 오류: 메시지를 stderr에 찍고 종료 코드 2로 끝낸다
pub fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("에러: {msg}\n사용법: loadtest <URL> [옵션]  또는  loadtest -f a.json -f b.json  (--help, --template <PATH>)");
    std::process::exit(2)
}
