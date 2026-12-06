//! -v 용 임시 저장소: 응답 바디 전체를 디스크에 잠시 모아 두었다가 로그에 쓸 때 다시 읽는다.
//! 바디를 메모리에 쌓아 두지 않으려는 것이고, 파일은 만들자마자 지워서(유닉스) 종료되면 남지 않는다.
use std::{fs::{File, OpenOptions}, io::{Read, Seek, SeekFrom, Write}, sync::{Arc, Mutex}};

pub struct Spool {
    inner: Mutex<(File, u64)>, // (파일, 다음 쓸 위치)
}

/// 저장소에 넣어 둔 바디 하나
pub struct Saved {
    spool: Arc<Spool>,
    off: u64,
    len: usize,
}

impl Spool {
    pub fn create() -> std::io::Result<Arc<Spool>> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("loadtest-{}-{nanos}.body", std::process::id()));
        let f = OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;
        let _ = std::fs::remove_file(&path); // 열어 둔 핸들은 계속 쓸 수 있다. (윈도우는 지워지지 않아 임시 폴더에 남을 수 있음)
        Ok(Arc::new(Spool { inner: Mutex::new((f, 0)) }))
    }

    /// ponytail: 파일 쓰기가 동기 호출이라 -v 에서만 쓴다. 느려지면 spawn_blocking 이나 쓰기 전용 스레드로.
    pub fn save(self: &Arc<Self>, data: &[u8]) -> Option<Saved> {
        let mut g = self.inner.lock().ok()?;
        let (f, pos) = &mut *g;
        f.seek(SeekFrom::Start(*pos)).ok()?;
        f.write_all(data).ok()?;
        let off = *pos;
        *pos += data.len() as u64;
        Some(Saved { spool: self.clone(), off, len: data.len() })
    }
}

impl Saved {
    pub fn read(&self) -> Option<Vec<u8>> {
        let mut g = self.spool.inner.lock().ok()?;
        g.0.seek(SeekFrom::Start(self.off)).ok()?;
        let mut buf = vec![0; self.len];
        g.0.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_read_back_in_any_order() {
        let sp = Spool::create().unwrap();
        let a = sp.save(b"first").unwrap();
        let b = sp.save("두번째".as_bytes()).unwrap();
        let c = sp.save(b"").unwrap();
        assert_eq!(b.read().unwrap(), "두번째".as_bytes()); // 읽은 뒤에도 이어서 쓸 수 있어야 한다
        let d = sp.save(b"after read").unwrap();
        assert_eq!((a.read().unwrap(), c.read().unwrap(), d.read().unwrap()), (b"first".to_vec(), vec![], b"after read".to_vec()));
    }
}
