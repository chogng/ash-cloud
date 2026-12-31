//! Ash's normal session observer returns UTF-8 text. Keep the unmodified bytes
//! before that conversion for binary CLI output, with a single resumable cursor.
use anyhow::{Result, ensure};
use ash_cloud_protocol::execution::{BATCH, BATCH_FRAMES, STDERR, STDOUT};
use ash_file_access::Dir;
use ash_sandboxing::{
    FileSystemAccess, NetworkAccess, PreparedCommand, ProcessHandle, SandboxBackend,
    SandboxCommand, SandboxError, SandboxKind, SandboxLaunch, SandboxPolicy, SandboxProcess,
    SandboxProcessExitStatus,
};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{Arc, Mutex},
};

const CHUNK: usize = 16 * 1024;
const RETAIN_BYTES: usize = 8 * 1024 * 1024;
const RETAIN_FRAMES: usize = 8192;

#[derive(Default, Clone)]
pub(super) struct Log(Arc<Mutex<Buffer>>);

#[derive(Default)]
struct Buffer {
    frames: VecDeque<Vec<u8>>,
    first: u64,
    end: u64,
}

pub(super) struct Page {
    pub start: u64,
    pub next: u64,
    pub more: bool,
    pub frames: Vec<Vec<u8>>,
}

impl Buffer {
    fn append(&mut self, channel: u8, bytes: &[u8]) {
        for chunk in bytes.chunks(CHUNK) {
            if let Some(frame) = self.frames.back_mut()
                && frame[0] == channel
                && frame.len() + chunk.len() <= CHUNK + 1
            {
                frame.extend_from_slice(chunk);
            } else {
                let mut frame = Vec::with_capacity(chunk.len() + 1);
                frame.push(channel);
                frame.extend_from_slice(chunk);
                self.frames.push_back(frame);
            }
            self.end += chunk.len() as u64;
            while self.end - self.first > RETAIN_BYTES as u64 || self.frames.len() > RETAIN_FRAMES {
                self.first += (self.frames.pop_front().unwrap().len() - 1) as u64;
            }
        }
    }
}

impl Log {
    pub fn read(&self, cursor: u64) -> Result<Page> {
        let buf = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Log unavailable"))?;
        ensure!(cursor <= buf.end, "Cursor beyond end of log");
        let start = cursor.max(buf.first);
        let mut next = start;
        let mut frames = Vec::new();
        let mut offset = buf.first;
        if start < buf.end {
            for frame in &buf.frames {
                let end = offset + (frame.len() - 1) as u64;
                if end > start {
                    if frames.len() == BATCH_FRAMES || end - start > BATCH as u64 {
                        break;
                    }
                    let skip = start.saturating_sub(offset) as usize;
                    let mut copy = vec![frame[0]];
                    copy.extend_from_slice(&frame[1 + skip..]);
                    frames.push(copy);
                    next = end;
                }
                offset = end;
            }
        }
        Ok(Page {
            start,
            next,
            more: next < buf.end,
            frames,
        })
    }
}

// The local user explicitly authorized arbitrary OS commands. This adapter can
// never serve a restricted launch. Ash still owns the process tree and pipes.
impl SandboxBackend for Log {
    fn kind(&self) -> SandboxKind {
        SandboxKind::Unrestricted
    }

    fn prepare(
        &self,
        cmd: &SandboxCommand,
        policy: SandboxPolicy,
        _: &Dir,
    ) -> Result<PreparedCommand, SandboxError> {
        if policy != SandboxPolicy::new(FileSystemAccess::FullAccess, NetworkAccess::Allowed) {
            return Err(SandboxError::UnsupportedPolicy(
                "Device grant requires full user access".into(),
            ));
        }
        // SandboxLaunch is Ash's hook for decorating the pipe readers.
        Ok(PreparedCommand::sandboxed(
            cmd,
            Capture(PreparedCommand::unrestricted(cmd), self.clone()),
        ))
    }
}

struct Capture(PreparedCommand, Log);

impl SandboxLaunch for Capture {
    fn spawn(self: Box<Self>, env: &[(String, String)]) -> Result<ProcessHandle, SandboxError> {
        let Self(command, log) = *self;
        Ok(ProcessHandle::new(Captured(command.spawn(env)?, log)))
    }
}

struct Captured(ProcessHandle, Log);
struct Pipe(Box<dyn Read + Send>, Log, u8);

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        if n > 0 {
            self.1
                .0
                .lock()
                .map_err(|_| io::Error::other("Log unavailable"))?
                .append(self.2, &buf[..n]);
        }
        Ok(n)
    }
}

impl SandboxProcess for Captured {
    fn leader_pid(&self) -> Option<u32> {
        self.0.leader_pid()
    }
    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.0.take_stdin()
    }
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        Some(Box::new(Pipe(
            self.0.take_stdout()?,
            self.1.clone(),
            STDOUT,
        )))
    }
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        Some(Box::new(Pipe(
            self.0.take_stderr()?,
            self.1.clone(),
            STDERR,
        )))
    }
    fn try_wait(&mut self) -> io::Result<Option<SandboxProcessExitStatus>> {
        self.0.try_wait()
    }
    fn close(&mut self) -> io::Result<()> {
        self.0.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_survives_coalescing_and_preserves_channels() {
        let log = Log::default();
        log.0.lock().unwrap().append(STDOUT, b"first");
        let cursor = log.read(0).unwrap().next;
        log.0.lock().unwrap().append(STDOUT, b"\xff\x00");
        log.0.lock().unwrap().append(STDERR, b"!");
        let page = log.read(cursor).unwrap();
        assert_eq!(page.frames, [vec![STDOUT, 255, 0], vec![STDERR, b'!']]);
        assert_eq!(page.next, cursor + 3);
        assert!(log.read(page.next + 1).is_err());
    }

    #[test]
    fn bounded_replay_reports_expired_prefix_and_pages() {
        let log = Log::default();
        log.0
            .lock()
            .unwrap()
            .append(STDOUT, &vec![1; RETAIN_BYTES + CHUNK]);
        let mut page = log.read(0).unwrap();
        assert_eq!(page.start, CHUNK as u64);
        assert!(page.more);
        while page.more {
            let cursor = page.next;
            page = log.read(cursor).unwrap();
            assert_eq!(page.start, cursor);
            assert!(page.next > cursor && page.next - cursor <= BATCH as u64);
        }
        assert_eq!(page.next, (RETAIN_BYTES + CHUNK) as u64);
    }
}
