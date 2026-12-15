//! The file operations the cache shares among threads and processes: positional reads and
//! writes that move no cursor another reader relies on, a rename over a file another process
//! reads, and a removal that tolerates losing a race to another process.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use tempfile::NamedTempFile;

/// Fills `buf` from `file` at `offset`, without moving a cursor another thread reads by.
pub(super) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        whole_at(
            buf.len(),
            offset,
            io::ErrorKind::UnexpectedEof,
            |done, at| file.seek_read(&mut buf[done..], at),
        )
    }
}

/// Writes all of `buf` to `file` at `offset`, without moving a cursor a reader shares.
pub(super) fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::write_all_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        whole_at(buf.len(), offset, io::ErrorKind::WriteZero, |done, at| {
            file.seek_write(&buf[done..], at)
        })
    }
}

/// Repeats `step` from `offset` until it has moved `len` bytes, each call given the bytes
/// moved so far and the file offset to resume at. A step moving nothing fails as `short`.
#[cfg(any(windows, test))]
fn whole_at(
    len: usize,
    offset: u64,
    short: io::ErrorKind,
    mut step: impl FnMut(usize, u64) -> io::Result<usize>,
) -> io::Result<()> {
    let mut done = 0;
    while done < len {
        match step(done, offset + done as u64)? {
            0 => return Err(short.into()),
            n => done += n,
        }
    }
    Ok(())
}

/// Renames the temporary file `tmp` to `to`, replacing what is there. `std::fs::rename` does
/// so on Windows while another process holds `to` open, where tempfile's `persist` is denied.
pub(super) fn replace(tmp: NamedTempFile, to: &Path) -> io::Result<()> {
    let (_, from) = tmp.keep().map_err(|e| e.error)?;
    fs::rename(&from, to).inspect_err(|_| {
        let _ = fs::remove_file(&from);
    })
}

/// Removes `path`, reporting whether it was there: another process may have removed it.
pub(super) fn remove(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::whole_at;
    use std::io;

    /// Runs `whole_at` over `len` bytes from offset 100 with steps returning `steps` in turn,
    /// and the (bytes done, offset) each step was called with.
    fn run(len: usize, steps: &[io::Result<usize>]) -> (io::Result<()>, Vec<(usize, u64)>) {
        let mut calls = Vec::new();
        let mut steps = steps.iter();
        let result = whole_at(len, 100, io::ErrorKind::UnexpectedEof, |done, at| {
            calls.push((done, at));
            match steps.next().expect("a step past the last") {
                Ok(n) => Ok(*n),
                Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
            }
        });
        (result, calls)
    }

    // A short step resumes past the bytes it moved, at the matching file offset.
    #[test]
    fn short_steps_resume_where_the_last_stopped() {
        let (result, calls) = run(10, &[Ok(3), Ok(4), Ok(3)]);
        assert!(result.is_ok());
        assert_eq!(calls, [(0, 100), (3, 103), (7, 107)]);
    }

    // A step moving nothing is the end of the file: the whole length cannot be moved.
    #[test]
    fn a_step_moving_nothing_fails_as_short() {
        let (result, calls) = run(10, &[Ok(6), Ok(0)]);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(calls.len(), 2);
    }

    #[test]
    fn a_failing_step_fails_the_whole_at_once() {
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let (result, calls) = run(10, &[Ok(2), Err(denied)]);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(calls.len(), 2);
    }

    #[test]
    fn an_empty_buffer_takes_no_step() {
        let (result, calls) = run(0, &[]);
        assert!(result.is_ok());
        assert_eq!(calls, [] as [(usize, u64); 0]);
    }
}
