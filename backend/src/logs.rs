//! 按文件和完整行的字节边界追踪 Nginx 日志，客户端只能选择固定日志源。
use crate::{
    App,
    error::{Error, Result},
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, header},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    hash::{DefaultHasher, Hasher},
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::Path,
    sync::Arc,
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const BLOCK: u64 = 64 * 1024;

/// 只接受网站 ID 和日志类型，实际目录由管理端解析。
#[derive(Deserialize)]
pub(crate) struct LogQuery {
    kind: String,
    site: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}

/// 返回时间正序的完整日志行。文件轮转、截断或增量超出窗口时重新定位。
#[derive(Serialize)]
pub(crate) struct LogBatch {
    lines: Vec<String>,
    cursor: Option<String>,
    reset: bool,
    skipped: bool,
}

/// 在阻塞线程中读取本地文件，避免定时追踪阻塞其他管理请求。
pub(crate) async fn read(
    State(app): State<Arc<App>>,
    Query(query): Query<LogQuery>,
) -> Result<(HeaderMap, Json<LogBatch>)> {
    let name = match query.kind.as_str() {
        "access" => "access.log",
        "error" => "error.log",
        _ => return Err(Error::bad("LOG_TYPE_INVALID", "未知日志类型")),
    };
    let limit = query.limit.unwrap_or(100);
    if !matches!(limit, 100 | 200 | 500 | 1000) {
        return Err(Error::bad("LOG_LIMIT_INVALID", "无效的日志条数"));
    }
    let directory = if let Some(id) = &query.site {
        let site = app.db()?.site(id)?;
        app.instance.join("logs/sites").join(site.directory)
    } else {
        app.instance.join("logs/nginx")
    };
    let batch =
        tokio::task::spawn_blocking(move || tail(&directory.join(name), limit, query.cursor))
            .await
            .map_err(|e| Error::Other(e.into()))??;
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((headers, Json(batch)))
}

/// 文件标识识别轮转，末尾片段指纹识别原地清空后快速回写的文件。
fn checkpoint(file: &mut File, identity: &str, offset: u64) -> std::io::Result<String> {
    let mut bytes = [0; 64];
    let len = offset.min(bytes.len() as u64);
    file.seek(SeekFrom::Start(offset - len))?;
    file.read_exact(&mut bytes[..len as usize])?;
    let mut hash = DefaultHasher::new();
    hash.write(&bytes[..len as usize]);
    Ok(format!("{identity}:{offset}:{}", hash.finish()))
}

/// 只读取游标之后的数据。初次打开时从文件尾分块向前寻找所需行数。
fn tail(path: &Path, limit: usize, cursor: Option<String>) -> Result<LogBatch> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        // 轮转重命名到 Nginx 重新打开文件有短暂间隔，保留原来的阅读位置。
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LogBatch {
                lines: vec![],
                cursor,
                reset: false,
                skipped: false,
            });
        }
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    let size = meta.len();
    let identity = format!("{}:{}", meta.dev(), meta.ino());
    let mut offset = 0;
    let mut reset = true;
    if let Some(previous) = &cursor
        && let Some(pos) = previous
            .split(':')
            .nth(2)
            .and_then(|s| s.parse::<u64>().ok())
        && pos <= size
        && checkpoint(&mut file, &identity, pos)? == *previous
    {
        offset = pos;
        reset = false;
    }
    if !reset && offset == size {
        return Ok(LogBatch {
            lines: vec![],
            cursor,
            reset,
            skipped: false,
        });
    }

    let floor = offset.max(size.saturating_sub(MAX_BYTES));
    let mut start = size;
    let mut blocks = Vec::new();
    let mut count = 0;
    while start > floor && count <= limit {
        let next = floor.max(start.saturating_sub(BLOCK));
        let mut block = vec![0; (start - next) as usize];
        file.seek(SeekFrom::Start(next))?;
        file.read_exact(&mut block)?;
        count += block.iter().filter(|&&byte| byte == b'\n').count();
        blocks.push(block);
        start = next;
    }
    let data: Vec<u8> = blocks.into_iter().rev().flatten().collect();
    // 文件尾可能还在写入，未换行的内容留到下一次请求。字节上限切断的首行不展示。
    let end = data.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let mut lines = data[..end]
        .rsplit(|&b| b == b'\n')
        .skip(1)
        .take(limit.min(count.saturating_sub(usize::from(start > offset))))
        .map(|line| String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned())
        .collect::<Vec<_>>();
    lines.reverse();
    let skipped = if reset {
        start > offset && count <= limit
    } else {
        start > offset || count > limit
    };
    let next = if end == 0 { offset } else { start + end as u64 };
    Ok(LogBatch {
        lines,
        cursor: Some(checkpoint(&mut file, &identity, next)?),
        reset: reset || skipped,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 首屏取最近的完整行，后续不重复返回或拆分中文日志。
    #[test]
    fn follows_complete_lines() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        write!(file, "old\nfirst\nsecond\n未").unwrap();
        let first = tail(file.path(), 2, None).unwrap();
        assert_eq!(first.lines, ["first", "second"]);
        assert!(!first.skipped);
        let idle = tail(file.path(), 2, first.cursor).unwrap();
        assert!(idle.lines.is_empty() && !idle.reset);
        writeln!(file, "完成").unwrap();
        let next = tail(file.path(), 2, idle.cursor).unwrap();
        assert_eq!(next.lines, ["未完成"]);
        assert!(!next.reset);
        write!(file, "a\nb\nc\n").unwrap();
        let burst = tail(file.path(), 2, next.cursor).unwrap();
        assert_eq!(burst.lines, ["b", "c"]);
        assert!(burst.reset && burst.skipped);
    }

    /// 轮转间隙、替换和同尺寸覆盖均不会误用旧的读取位置。
    #[test]
    fn follows_rotated_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("access.log");
        std::fs::write(&path, "before\n").unwrap();
        let first = tail(&path, 100, None).unwrap();
        std::fs::rename(&path, dir.path().join("access.log.1")).unwrap();
        let gap = tail(&path, 100, first.cursor).unwrap();
        assert!(!gap.reset);
        std::fs::write(&path, "new\n").unwrap();
        let new = tail(&path, 100, gap.cursor).unwrap();
        assert!(new.reset);
        assert_eq!(new.lines, ["new"]);
        std::fs::write(&path, "abc\n").unwrap();
        let replaced = tail(&path, 100, new.cursor).unwrap();
        assert!(replaced.reset);
        assert_eq!(replaced.lines, ["abc"]);
    }

    /// 大文件使用块边界定位，首行被截断时不输出残片。
    #[test]
    fn bounds_tail_reads() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "{}", "x".repeat(MAX_BYTES as usize + 5)).unwrap();
        write!(file, "one\ntwo\n").unwrap();
        let batch = tail(file.path(), 100, None).unwrap();
        assert_eq!(batch.lines, ["one", "two"]);
        assert!(batch.skipped);
    }
}
