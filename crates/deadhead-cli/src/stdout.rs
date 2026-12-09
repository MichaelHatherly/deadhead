//! Standard output for every command. A reader that closes the pipe early, as `head` does,
//! has taken what it wanted, so a broken pipe ends the write quietly rather than failing
//! the run or changing its exit status.

use std::io::{self, Write};

/// Writes `text` to stdout and flushes it, treating a closed pipe as done.
pub fn print(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        written => written,
    }
}
